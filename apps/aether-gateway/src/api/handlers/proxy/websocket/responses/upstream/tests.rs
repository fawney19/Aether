use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use aether_contracts::ExecutionTimeouts;

use crate::execution::serving::AiExecutionDecision;

use super::{
    complete_responses_websocket_upstream_send, resolve_upstream_handshake_deadline,
    ResponsesWebSocketUpstreamBindError, DEFAULT_UPSTREAM_HANDSHAKE_DEADLINE_MS,
};
use crate::api::handlers::proxy::websocket::responses::turn::UpstreamRequestState;
use crate::api::handlers::proxy::websocket::transport::WebSocketWriteError;

struct ReadySendThatRequestsSupervisorCancellation {
    cancellation_requested: Arc<AtomicBool>,
}

struct MutablePermitHealth(Arc<AtomicBool>);

impl aether_runtime_base::AdmissionPermitHealth for MutablePermitHealth {
    fn is_healthy(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

impl Future for ReadySendThatRequestsSupervisorCancellation {
    type Output = Result<(), WebSocketWriteError>;

    fn poll(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Self::Output> {
        // Model the socket writer waking an already-running outer
        // supervisor in the same poll in which it reports a successful
        // provider transfer. The supervisor cannot drop this future until
        // control returns from this poll.
        self.cancellation_requested.store(true, Ordering::Release);
        Poll::Ready(Ok(()))
    }
}

#[tokio::test]
async fn successful_send_marks_attempt_before_returning_to_cancelling_supervisor() {
    let cancellation_requested = Arc::new(AtomicBool::new(false));
    let upstream_request_sent = Arc::new(AtomicBool::new(false));
    let state_by_handoff = Arc::clone(&upstream_request_sent);

    let result = complete_responses_websocket_upstream_send(
        ReadySendThatRequestsSupervisorCancellation {
            cancellation_requested: Arc::clone(&cancellation_requested),
        },
        async { Ok(()) },
        None,
        move |state| {
            if state == UpstreamRequestState::Sent {
                state_by_handoff.store(true, Ordering::Release);
            }
        },
    )
    .await;

    assert_eq!(result, Ok(()));
    assert!(cancellation_requested.load(Ordering::Acquire));
    assert!(
            upstream_request_sent.load(Ordering::Acquire),
            "a successful provider write must transfer lifecycle ownership before an outer supervisor can cancel the send future"
        );
}

#[tokio::test]
async fn unhealthy_plan_permit_rejects_before_polling_the_upstream_send() {
    let healthy = Arc::new(AtomicBool::new(false));
    let permit =
        aether_runtime_base::AdmissionPermit::from_parts(None, Some(MutablePermitHealth(healthy)))
            .expect("test permit");
    let send_polled = Arc::new(AtomicBool::new(false));
    let send_polled_by_future = Arc::clone(&send_polled);

    let result = complete_responses_websocket_upstream_send(
        async move {
            send_polled_by_future.store(true, Ordering::Release);
            Ok(())
        },
        async { Ok(()) },
        Some(&permit),
        |_| {},
    )
    .await;

    assert_eq!(
        result,
        Err(super::ResponsesWebSocketUpstreamSendError::PlanUsagePermitLost)
    );
    assert!(!send_polled.load(Ordering::Acquire));
}

#[tokio::test]
async fn plan_permit_loss_after_send_start_does_not_cancel_the_send() {
    let healthy = Arc::new(AtomicBool::new(true));
    let permit = aether_runtime_base::AdmissionPermit::from_parts(
        None,
        Some(MutablePermitHealth(Arc::clone(&healthy))),
    )
    .expect("test permit");
    let flush_started = Arc::new(tokio::sync::Notify::new());
    let allow_flush_to_finish = Arc::new(tokio::sync::Notify::new());
    let flush_started_by_future = Arc::clone(&flush_started);
    let allow_flush_to_finish_by_future = Arc::clone(&allow_flush_to_finish);
    let marked_possibly_sent = Arc::new(AtomicBool::new(false));
    let marked_possibly_sent_by_callback = Arc::clone(&marked_possibly_sent);
    let marked_sent = Arc::new(AtomicBool::new(false));
    let marked_sent_by_callback = Arc::clone(&marked_sent);

    let send = complete_responses_websocket_upstream_send(
        async { Ok(()) },
        async move {
            flush_started_by_future.notify_one();
            allow_flush_to_finish_by_future.notified().await;
            Ok(())
        },
        Some(&permit),
        move |state| match state {
            UpstreamRequestState::PossiblySent => {
                marked_possibly_sent_by_callback.store(true, Ordering::Release)
            }
            UpstreamRequestState::Sent => marked_sent_by_callback.store(true, Ordering::Release),
            UpstreamRequestState::NotStarted => {}
        },
    );
    let revoke = async move {
        flush_started.notified().await;
        healthy.store(false, Ordering::Release);
        allow_flush_to_finish.notify_one();
    };
    let (result, ()) = tokio::join!(send, revoke);

    assert_eq!(result, Ok(()));
    assert!(marked_possibly_sent.load(Ordering::Acquire));
    assert!(marked_sent.load(Ordering::Acquire));
}

#[tokio::test]
async fn flush_failure_keeps_the_attempt_possibly_sent() {
    let observed = Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed_by_callback = Arc::clone(&observed);

    let result = complete_responses_websocket_upstream_send(
        async { Ok(()) },
        async { Err(WebSocketWriteError::TimedOut) },
        None,
        move |state| observed_by_callback.lock().expect("states").push(state),
    )
    .await;

    assert_eq!(
        result,
        Err(super::ResponsesWebSocketUpstreamSendError::Transport(
            WebSocketWriteError::TimedOut
        ))
    );
    assert_eq!(
        *observed.lock().expect("states"),
        vec![UpstreamRequestState::PossiblySent]
    );
}

fn sample_decision() -> AiExecutionDecision {
    AiExecutionDecision {
        target: Default::default(),
        action: "local".to_string(),
        decision_kind: None,
        execution_strategy: None,
        conversion_mode: None,
        request_id: None,
        candidate_id: None,
        provider_name: None,
        provider_type: Some("custom".to_string()),
        provider_id: None,
        endpoint_id: None,
        key_id: None,
        upstream_base_url: None,
        upstream_url: Some("https://example.test/v1/responses".to_string()),
        provider_request_method: None,
        auth_header: None,
        auth_value: None,
        provider_api_format: Some("openai:responses".to_string()),
        client_api_format: Some("openai:responses".to_string()),
        provider_contract: None,
        client_contract: None,
        model_name: None,
        mapped_model: Some("provider-model".to_string()),
        prompt_cache_key: None,
        extra_headers: std::collections::BTreeMap::new(),
        provider_request_headers: std::collections::BTreeMap::new(),
        provider_request_body: None,
        provider_request_body_base64: None,
        content_type: None,
        content_encoding: None,
        request_gzip: None,
        proxy: None,
        transport_profile: None,
        timeouts: None,
        upstream_is_stream: true,
        report_kind: None,
        report_context: None,
        auth_context: None,
    }
}

#[test]
fn handshake_deadline_defaults_to_30s_without_configured_timeouts() {
    let decision = sample_decision();
    let deadline = resolve_upstream_handshake_deadline(&decision);
    assert_eq!(
        deadline,
        Duration::from_millis(DEFAULT_UPSTREAM_HANDSHAKE_DEADLINE_MS)
    );
}

#[test]
fn handshake_deadline_uses_first_byte_ms_when_shorter_than_default() {
    let mut decision = sample_decision();
    decision.timeouts = Some(ExecutionTimeouts {
        first_byte_ms: Some(10_000),
        total_ms: Some(60_000),
        ..ExecutionTimeouts::default()
    });
    let deadline = resolve_upstream_handshake_deadline(&decision);
    assert_eq!(deadline, Duration::from_millis(10_000));
}

#[test]
fn handshake_deadline_uses_total_ms_when_shorter_than_first_byte_and_default() {
    let mut decision = sample_decision();
    decision.timeouts = Some(ExecutionTimeouts {
        first_byte_ms: Some(25_000),
        total_ms: Some(8_000),
        ..ExecutionTimeouts::default()
    });
    let deadline = resolve_upstream_handshake_deadline(&decision);
    assert_eq!(deadline, Duration::from_millis(8_000));
}

#[test]
fn handshake_deadline_ignores_zero_values() {
    let mut decision = sample_decision();
    decision.timeouts = Some(ExecutionTimeouts {
        first_byte_ms: Some(0),
        total_ms: Some(0),
        ..ExecutionTimeouts::default()
    });
    let deadline = resolve_upstream_handshake_deadline(&decision);
    assert_eq!(
        deadline,
        Duration::from_millis(DEFAULT_UPSTREAM_HANDSHAKE_DEADLINE_MS)
    );
}

#[test]
fn handshake_deadline_does_not_exceed_default_even_with_larger_configured_values() {
    let mut decision = sample_decision();
    decision.timeouts = Some(ExecutionTimeouts {
        first_byte_ms: Some(120_000),
        total_ms: Some(600_000),
        ..ExecutionTimeouts::default()
    });
    let deadline = resolve_upstream_handshake_deadline(&decision);
    assert_eq!(
        deadline,
        Duration::from_millis(DEFAULT_UPSTREAM_HANDSHAKE_DEADLINE_MS)
    );
}

#[tokio::test]
async fn bind_responses_upstream_times_out_against_stalled_server() {
    use super::bind_responses_upstream;
    use crate::api::handlers::proxy::websocket::responses::adapter::resolve_responses_websocket_adapter;
    use crate::execution::serving::ResponsesWebSocketBodyNormalization;
    use serde_json::json;

    // 启动一个接受 TCP 连接但永不完成 HTTP Upgrade 的 mock 服务器
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("mock listener should bind");
    let addr = listener.local_addr().expect("should have local addr");
    let _server = tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            // 接受连接但不发送任何 HTTP 响应，模拟 stalled handshake
            tokio::spawn(async move {
                let _hold = socket;
                tokio::time::sleep(Duration::from_secs(300)).await;
            });
        }
    });

    let mut decision = sample_decision();
    decision.upstream_url = Some(format!("http://{addr}/v1/responses"));
    // 设置极短的 deadline 以便测试快速完成
    decision.timeouts = Some(ExecutionTimeouts {
        first_byte_ms: Some(100),
        total_ms: Some(200),
        ..ExecutionTimeouts::default()
    });
    decision.provider_request_body = Some(json!({"model": "test-model"}));

    let adapter = resolve_responses_websocket_adapter(
        crate::execution::orchestration::ResponsesWebSocketAdapter::Standard,
    );
    let result = bind_responses_upstream(
        &decision,
        ResponsesWebSocketBodyNormalization::for_tests("test-model"),
        &json!({"type": "response.create", "model": "test-model"}),
        adapter,
        None,
        |_| {},
    )
    .await;

    assert_eq!(
        result.err().expect("bind should fail with timeout"),
        ResponsesWebSocketUpstreamBindError::Transport(
            "responses_websocket_upstream_handshake_timeout"
        )
    );
}
