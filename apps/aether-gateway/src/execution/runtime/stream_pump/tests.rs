use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use aether_contracts::tunnel_security::TUNNEL_SECURITY_NON_TLS_REQUIRED;
use aether_contracts::{ExecutionPlan, ExecutionTimeouts, RequestBody};
use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;
use aether_data_runtime::repository::proxy_nodes::{InMemoryProxyNodeRepository, StoredProxyNode};
use async_stream::stream;
use axum::body::{Body, Bytes};
use axum::extract::ws::Message;
use axum::routing::post;
use axum::{http::header, http::HeaderValue, Router};
use base64::Engine as _;
use futures_util::StreamExt;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;

use super::{
    build_direct_execution_frame_stream, encode_error_frame, finalize_stream_terminal_summary,
    observe_stream_chunk, should_buffer_non_stream_response,
    should_treat_upstream_response_as_stream, UPSTREAM_STREAM_READ_ERROR_MESSAGE,
};
use crate::execution::runtime::transport::{
    execute_stream_plan_via_local_tunnel, DirectSyncExecutionRuntime, DirectUpstreamResponse,
};
use crate::execution::serving::api::StreamingStandardTerminalObserver;
use crate::infrastructure::tunnel::{tunnel_protocol, TunnelProxyConn};
use crate::AppState;

fn tunnel_proxy_snapshot(base_url: String) -> aether_contracts::ProxySnapshot {
    aether_contracts::ProxySnapshot {
        enabled: Some(true),
        mode: Some("tunnel".into()),
        node_id: Some("node-1".into()),
        label: Some("relay-node".into()),
        url: None,
        extra: Some(serde_json::json!({"tunnel_base_url": base_url})),
    }
}

const LOCAL_TUNNEL_TEST_PSK: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";
const LOCAL_TUNNEL_TEST_GENERATION: &str = "stream-pump-test-generation-1";

fn authenticated_local_tunnel_test_state() -> AppState {
    let node = StoredProxyNode::new(
        "node-1".to_string(),
        "Node 1".to_string(),
        "127.0.0.1".to_string(),
        0,
        false,
        "online".to_string(),
        30,
        1,
        0,
        0,
        0,
        0,
        true,
        true,
        1,
    )
    .expect("tunnel node should build")
    .with_runtime_fields(
        None,
        None,
        None,
        None,
        Some(serde_json::json!({
            "tunnel_security": {
                "mode": TUNNEL_SECURITY_NON_TLS_REQUIRED,
                "encryption_key": LOCAL_TUNNEL_TEST_PSK,
            }
        })),
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .with_tunnel_generation(LOCAL_TUNNEL_TEST_GENERATION.to_string());
    let data = crate::data::GatewayDataState::with_proxy_node_repository_for_tests(Arc::new(
        InMemoryProxyNodeRepository::seed([node]),
    ))
    .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY);
    AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(data)
}

async fn recv_tunnel_test_frame(
    proxy_rx: &mut aether_runtime_base::BoundedQueueReceiver<Message>,
    description: &str,
) -> Message {
    tokio::time::timeout(Duration::from_secs(5), proxy_rx.recv())
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {description}"))
        .unwrap_or_else(|| panic!("proxy channel closed before {description}"))
}

#[test]
fn sync_to_stream_bridge_leaves_connect_frames_intact() {
    let framed = [0, 0, 0, 0, 2, b'{', b'}'];
    for content_type in ["application/connect+json", "application/connect+proto"] {
        let headers = BTreeMap::from([("content-type".to_owned(), content_type.to_owned())]);
        let result = super::maybe_bridge_non_sse_sync_json_to_stream(
            200,
            &headers,
            &framed,
            "openai:chat",
            &Value::Null,
        );
        assert!(matches!(result, Ok(None)));
    }
}

#[test]
fn treats_kiro_eventstream_envelope_as_stream_even_when_content_type_is_json() {
    let headers = BTreeMap::from([("content-type".into(), "application/json".into())]);
    let report_context = serde_json::json!({
        "envelope_name": "kiro:generateAssistantResponse",
    });

    assert!(should_treat_upstream_response_as_stream(
        &headers,
        &report_context
    ));
}

#[test]
fn buffers_declared_non_stream_responses_without_relying_on_content_length() {
    let streaming_context = serde_json::json!({
        "provider_api_format": "openai:chat",
        "client_api_format": "openai:chat",
        "upstream_is_stream": true,
    });
    let non_stream_context = serde_json::json!({
        "provider_api_format": "openai:image",
        "client_api_format": "openai:responses",
        "upstream_is_stream": false,
    });

    assert!(!should_buffer_non_stream_response(
        &BTreeMap::from([("content-type".into(), "application/json".into())]),
        None,
        &streaming_context
    ));
    assert!(should_buffer_non_stream_response(
        &BTreeMap::from([("content-type".into(), "application/json".into())]),
        None,
        &non_stream_context
    ));
    assert!(should_buffer_non_stream_response(
        &BTreeMap::from([
            ("content-type".into(), "application/json".into()),
            ("content-length".into(), "128".into()),
        ]),
        Some(128),
        &streaming_context
    ));
    assert!(!should_buffer_non_stream_response(
        &BTreeMap::from([("content-type".into(), "text/event-stream".into())]),
        None,
        &non_stream_context
    ));
}

#[test]
fn error_frames_do_not_include_transport_details() {
    let secret = "Bearer stream-secret https://user:password@example.test/private";
    let frame = encode_error_frame(secret.to_string()).expect("error frame should encode");
    let frame = String::from_utf8(frame.to_vec()).expect("error frame should be utf8");

    assert!(frame.contains(UPSTREAM_STREAM_READ_ERROR_MESSAGE));
    assert!(!frame.contains(secret));
    assert!(!frame.contains("stream-secret"));
}

#[test]
fn oversized_usage_line_preserves_subsequent_terminal_observation() {
    let mut observer = StreamingStandardTerminalObserver::default();
    let report_context = serde_json::json!({
        "provider_api_format": "openai:chat",
        "client_api_format": "openai:chat",
    });
    let oversized = vec![b'x'; 1024 * 1024 + 1];
    observe_stream_chunk(&mut observer, &report_context, None, &oversized);
    observe_stream_chunk(
            &mut observer,
            &report_context,
            None,
            b"tail\n\ndata: {\"id\":\"after-oversize\",\"object\":\"chat.completion.chunk\",\"model\":\"example\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        );
    let summary = finalize_stream_terminal_summary(&mut observer, &report_context, None).unwrap();
    assert!(summary.observation_error.is_some());
    assert!(summary.parser_error.is_none());
    assert!(summary.observed_finish);
    assert_eq!(summary.finish_reason.as_deref(), Some("stop"));
    assert_eq!(summary.response_id.as_deref(), Some("after-oversize"));
}

#[tokio::test]
async fn direct_execution_frame_stream_reports_ttfb_after_first_upstream_chunk() {
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("local addr should resolve");
    let app = Router::new().route(
        "/chat",
        post(|| async {
            let stream = stream! {
                tokio::time::sleep(Duration::from_millis(25)).await;
                yield Ok::<Bytes, Infallible>(Bytes::from_static(b"data: hello\n\n"));
                yield Ok::<Bytes, Infallible>(Bytes::from_static(b"data: [DONE]\n\n"));
            };
            let mut response = axum::http::Response::new(Body::from_stream(stream));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/event-stream"),
            );
            response
        }),
    );
    let server = tokio::spawn(async move {
        axum::serve(listener, app)
            .await
            .expect("test server should run");
    });

    let execution = DirectSyncExecutionRuntime::new()
        .execute_stream(&ExecutionPlan {
            target: Default::default(),
            request_id: "req-stream-ttfb-1".into(),
            candidate_id: Some("cand-stream-ttfb-1".into()),
            provider_name: Some("openai".into()),
            provider_id: "prov-1".into(),
            endpoint_id: "ep-1".into(),
            key_id: "key-1".into(),
            method: "POST".into(),
            url: format!("http://{addr}/chat"),
            headers: BTreeMap::from([("content-type".into(), "application/json".into())]),
            content_type: Some("application/json".into()),
            content_encoding: None,
            body: RequestBody::from_json(serde_json::json!({"stream": true})),
            stream: true,
            client_api_format: "openai:chat".into(),
            provider_api_format: "openai:chat".into(),
            model_name: Some("gpt-5".into()),
            proxy: None,
            transport_profile: None,
            timeouts: Some(ExecutionTimeouts {
                connect_ms: Some(5_000),
                total_ms: Some(5_000),
                ..ExecutionTimeouts::default()
            }),
        })
        .await
        .expect("stream execution should succeed");

    let frame_output = build_direct_execution_frame_stream(execution)
        .map(|item| item.expect("frame should encode"))
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .map(|bytes| String::from_utf8(bytes.to_vec()).expect("frame should be utf8"))
        .collect::<String>();

    server.abort();

    let telemetry_ttfb_ms = frame_output
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|frame| {
            (frame.get("type").and_then(Value::as_str) == Some("telemetry")).then(|| {
                frame
                    .get("payload")
                    .and_then(|payload| payload.get("telemetry"))
                    .and_then(|telemetry| telemetry.get("ttfb_ms"))
                    .and_then(Value::as_u64)
            })?
        });

    assert!(
        telemetry_ttfb_ms.is_some_and(|value| value > 0),
        "telemetry frame should include a measured ttfb"
    );
}

#[tokio::test]
async fn direct_execution_frame_stream_applies_first_byte_timeout_after_headers() {
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("local addr should resolve");
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("client should connect");
        let mut request = [0_u8; 1024];
        let _ = socket
            .read(&mut request)
            .await
            .expect("request should read");
        socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n",
                )
                .await
                .expect("headers should write");
        socket.flush().await.expect("headers should flush");
        tokio::time::sleep(Duration::from_millis(200)).await;
        let _ = socket.write_all(b"d\r\ndata: hello\n\n\r\n0\r\n\r\n").await;
    });

    let execution = DirectSyncExecutionRuntime::new()
        .execute_stream(&ExecutionPlan {
            target: Default::default(),
            request_id: "req-stream-first-byte-timeout".into(),
            candidate_id: Some("cand-stream-first-byte-timeout".into()),
            provider_name: Some("openai".into()),
            provider_id: "prov-1".into(),
            endpoint_id: "ep-1".into(),
            key_id: "key-1".into(),
            method: "POST".into(),
            url: format!("http://{addr}/chat"),
            headers: BTreeMap::from([("content-type".into(), "application/json".into())]),
            content_type: Some("application/json".into()),
            content_encoding: None,
            body: RequestBody::from_json(serde_json::json!({"stream": true})),
            stream: true,
            client_api_format: "openai:chat".into(),
            provider_api_format: "openai:chat".into(),
            model_name: Some("gpt-5".into()),
            proxy: None,
            transport_profile: None,
            timeouts: Some(ExecutionTimeouts {
                first_byte_ms: Some(50),
                total_ms: Some(5_000),
                ..ExecutionTimeouts::default()
            }),
        })
        .await
        .expect("stream execution should receive response headers");

    let frames = build_direct_execution_frame_stream(execution)
        .map(|item| item.expect("frame should encode"))
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .map(|bytes| String::from_utf8(bytes.to_vec()).expect("frame should be utf8"))
        .collect::<Vec<_>>();

    server.abort();

    let error_frame = frames
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).expect("frame should parse"))
        .find(|frame| frame.get("type").and_then(Value::as_str) == Some("error"))
        .expect("timeout should emit an error frame");

    assert_eq!(
        error_frame
            .get("payload")
            .and_then(|payload| payload.get("error"))
            .and_then(|error| error.get("kind"))
            .and_then(Value::as_str),
        Some("first_byte_timeout")
    );
    assert!(error_frame
        .get("payload")
        .and_then(|payload| payload.get("error"))
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
        .is_some_and(|message| message.contains("provider stream first byte timeout after 50 ms")));
    let error = error_frame
        .get("payload")
        .and_then(|payload| payload.get("error"))
        .expect("timeout error should exist");
    assert_eq!(error.get("upstream_status"), None);
    assert_eq!(error.get("retryable"), Some(&Value::Bool(true)));
    assert_eq!(error.get("failover_recommended"), Some(&Value::Bool(true)));
}

#[tokio::test]
async fn direct_execution_frame_stream_enforces_idle_timeout_after_first_byte() {
    for (content_type, first_chunk, expect_timeout, provider_format) in [
            ("text/event-stream", "data: hello\n\n", true, "openai:chat"),
            ("application/json", "{\"message\":", true, "openai:chat"),
            ("text/event-stream", "data: [DONE]\n\n", false, "openai:chat"),
            ("text/event-stream", "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\"}}\n\n", false, "openai:responses"),
            ("text/event-stream", "event: response.incomplete\ndata: {\"type\":\"response.incomplete\",\"response\":{}}\n\n", true, "openai:responses"),
        ] {
            let listener = crate::tests::support::bind_loopback_listener().await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0_u8; 4096];
                assert!(socket.read(&mut request).await.unwrap() > 0);
                let response = if content_type == "application/json" {
                    format!("HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\ncontent-length: 1024\r\n\r\n{first_chunk}")
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\ntransfer-encoding: chunked\r\n\r\n{:x}\r\n{first_chunk}\r\n",
                        first_chunk.len(),
                    )
                };
                socket.write_all(response.as_bytes()).await.unwrap();
                socket.flush().await.unwrap();
                tokio::time::sleep(Duration::from_secs(5)).await;
            });
            let execution = DirectSyncExecutionRuntime::new()
                .execute_stream(&ExecutionPlan {
                    target: Default::default(),
                    request_id: "req-stream-idle-timeout".into(),
                    candidate_id: Some("cand-stream-idle-timeout".into()),
                    provider_name: Some("openai".into()),
                    provider_id: "prov-1".into(),
                    endpoint_id: "ep-1".into(),
                    key_id: "key-1".into(),
                    method: "POST".into(),
                    url: format!("http://{addr}/chat"),
                    headers: BTreeMap::from([("content-type".into(), "application/json".into())]),
                    content_type: Some("application/json".into()),
                    content_encoding: None,
                    body: RequestBody::from_json(serde_json::json!({"stream": true})),
                    stream: true,
                    client_api_format: "openai:chat".into(),
                    provider_api_format: provider_format.into(),
                    model_name: Some("gpt-5".into()),
                    proxy: None,
                    transport_profile: None,
                    timeouts: Some(ExecutionTimeouts {
                        first_byte_ms: Some(1_000),
                        read_ms: Some(10),
                        ..ExecutionTimeouts::default()
                    }),
                })
                .await
                .expect("stream response headers");
            let frames = tokio::time::timeout(
                Duration::from_secs(1),
                build_direct_execution_frame_stream(execution).collect::<Vec<_>>(),
            )
            .await;
            server.abort();
            let frames = frames
                .expect("idle timeout must terminate both SSE and buffered JSON")
                .into_iter()
                .map(|line| serde_json::from_slice::<Value>(&line.unwrap()).unwrap())
                .collect::<Vec<_>>();
            let errors = frames
                .iter()
                .filter(|frame| frame["type"] == "error")
                .collect::<Vec<_>>();
            assert_eq!(errors.len(), usize::from(expect_timeout));
            if expect_timeout {
                assert_eq!(errors[0]["payload"]["error"]["kind"], "read_timeout");
                assert_eq!(errors[0]["payload"]["error"]["phase"], "stream_read");
            }
            assert!(frames.iter().any(|frame| frame["type"] == "eof"));
            assert_eq!(
                frames.iter().any(|frame| frame["type"] == "data"),
                content_type == "text/event-stream"
            );
        }
}

#[tokio::test]
async fn direct_execution_frame_stream_emits_telemetry_before_first_data_frame() {
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("local addr should resolve");
    let server = tokio::spawn(async move {
        let app = Router::new().route(
            "/stream",
            post(|| async {
                let body_stream = stream! {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    yield Ok::<Bytes, Infallible>(Bytes::from_static(b"data: hello\n\n"));
                };
                (
                    [(
                        header::CONTENT_TYPE,
                        HeaderValue::from_static("text/event-stream"),
                    )],
                    Body::from_stream(body_stream),
                )
            }),
        );
        axum::serve(listener, app)
            .await
            .expect("server should start");
    });

    let runtime = DirectSyncExecutionRuntime::new();
    let execution = runtime
        .execute_stream(&ExecutionPlan {
            target: Default::default(),
            request_id: "req-telemetry-order".to_string(),
            candidate_id: Some("cand-telemetry-order".to_string()),
            provider_name: Some("OpenAI".to_string()),
            provider_id: "provider-1".to_string(),
            endpoint_id: "endpoint-1".to_string(),
            key_id: "key-1".to_string(),
            method: "POST".to_string(),
            url: format!("http://{addr}/stream"),
            headers: BTreeMap::new(),
            content_type: None,
            content_encoding: None,
            body: RequestBody {
                json_body: None,
                body_bytes_b64: None,
                body_ref: None,
            },
            stream: true,
            client_api_format: "openai:chat".to_string(),
            provider_api_format: "openai:chat".to_string(),
            model_name: Some("gpt-5".into()),
            proxy: None,
            transport_profile: None,
            timeouts: Some(ExecutionTimeouts {
                connect_ms: Some(5_000),
                total_ms: Some(5_000),
                ..ExecutionTimeouts::default()
            }),
        })
        .await
        .expect("stream execution should succeed");

    let frames = build_direct_execution_frame_stream(execution)
        .map(|item| item.expect("frame should encode"))
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .map(|bytes| String::from_utf8(bytes.to_vec()).expect("frame should be utf8"))
        .collect::<Vec<_>>();

    server.abort();

    let frame_types = frames
        .iter()
        .map(|line| {
            serde_json::from_str::<Value>(line)
                .expect("frame should parse")
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        })
        .collect::<Vec<_>>();

    let first_data_idx = frame_types
        .iter()
        .position(|kind| kind == "data")
        .expect("data frame should exist");
    let first_telemetry_idx = frame_types
        .iter()
        .position(|kind| kind == "telemetry")
        .expect("telemetry frame should exist");

    assert!(
        first_telemetry_idx < first_data_idx,
        "first telemetry frame should be emitted before the first data frame"
    );
}

#[tokio::test]
async fn direct_execution_frame_stream_bridges_sync_json_body_to_sse_for_standard_stream_request() {
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("local addr should resolve");
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("client should connect");
        let mut request = [0_u8; 4096];
        let _ = socket
            .read(&mut request)
            .await
            .expect("request should read");
        let body = serde_json::to_vec(&serde_json::json!({
            "id": "resp_sync_bridge_123",
            "object": "response",
            "model": "gpt-5.4",
            "status": "completed",
            "output": [{
                "type": "message",
                "id": "msg_sync_bridge_123",
                "role": "assistant",
                "content": [{
                    "type": "output_text",
                    "text": "Hello from buffered JSON stream",
                    "annotations": []
                }]
            }],
            "usage": {
                "input_tokens": 1,
                "output_tokens": 2,
                "total_tokens": 3
            }
        }))
        .expect("json should encode");
        socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .expect("headers should write");
        socket.flush().await.expect("headers should flush");
        tokio::time::sleep(Duration::from_millis(75)).await;
        socket.write_all(&body).await.expect("body should write");
    });

    let runtime = DirectSyncExecutionRuntime::new();
    let execution = runtime
        .execute_stream(&ExecutionPlan {
            target: Default::default(),
            request_id: "req-sync-bridge".to_string(),
            candidate_id: Some("cand-sync-bridge".to_string()),
            provider_name: Some("OpenAI".to_string()),
            provider_id: "provider-1".to_string(),
            endpoint_id: "endpoint-1".to_string(),
            key_id: "key-1".to_string(),
            method: "POST".to_string(),
            url: format!("http://{addr}/responses"),
            headers: BTreeMap::new(),
            content_type: None,
            content_encoding: None,
            body: RequestBody::from_json(serde_json::json!({
                "model": "gpt-5.4",
                "input": "hello",
                "stream": true
            })),
            stream: true,
            client_api_format: "openai:responses".to_string(),
            provider_api_format: "openai:responses".to_string(),
            model_name: Some("gpt-5.4".into()),
            proxy: None,
            transport_profile: None,
            timeouts: Some(ExecutionTimeouts {
                connect_ms: Some(5_000),
                total_ms: Some(5_000),
                ..ExecutionTimeouts::default()
            }),
        })
        .await
        .expect("stream execution should succeed");
    let expected_observation = execution.response_observation.clone();
    assert!(
        expected_observation.response_headers_observed_at_unix_ms
            >= expected_observation.request_started_at_unix_ms
    );
    assert!(!expected_observation.request_order_id.is_empty());

    let frames = build_direct_execution_frame_stream(execution)
        .map(|item| item.expect("frame should encode"))
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .map(|bytes| String::from_utf8(bytes.to_vec()).expect("frame should be utf8"))
        .collect::<Vec<_>>();

    server.abort();

    let header_frame: Value = serde_json::from_str(&frames[0]).expect("headers frame should parse");
    let encoded_observation: aether_contracts::ExecutionResponseObservation =
        serde_json::from_value(header_frame["payload"]["response_observation"].clone())
            .expect("headers frame should retain the response observation");
    assert_eq!(encoded_observation, expected_observation);
    assert_eq!(
        header_frame
            .get("payload")
            .and_then(|payload| payload.get("headers"))
            .and_then(|headers| headers.get("content-type"))
            .and_then(Value::as_str),
        Some("text/event-stream")
    );

    let data_frame = frames
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).expect("frame should parse"))
        .find(|frame| frame.get("type").and_then(Value::as_str) == Some("data"))
        .expect("data frame should exist");
    let bridged_body = base64::engine::general_purpose::STANDARD
        .decode(
            data_frame
                .get("payload")
                .and_then(|payload| payload.get("chunk_b64"))
                .and_then(Value::as_str)
                .expect("chunk_b64 should exist"),
        )
        .expect("data frame should decode");
    let bridged_text = String::from_utf8(bridged_body).expect("bridged body should be utf8");
    assert!(bridged_text.contains("event: response.output_text.delta"));
    assert!(bridged_text.contains("\"delta\":\"Hello from buffered JSON stream\""));
    assert!(bridged_text.contains("event: response.completed"));

    let eof_frame = frames
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).expect("frame should parse"))
        .find(|frame| frame.get("type").and_then(Value::as_str) == Some("eof"))
        .expect("eof frame should exist");
    assert_eq!(
        eof_frame
            .get("payload")
            .and_then(|payload| payload.get("summary"))
            .and_then(|summary| summary.get("response_id"))
            .and_then(Value::as_str),
        Some("resp_sync_bridge_123")
    );
}

#[tokio::test]
async fn direct_execution_frame_stream_bridges_openai_image_sync_json_to_image_sse() {
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("local addr should resolve");
    let generated_image = "a".repeat(32 * 1024);
    let expected_image = generated_image.clone();
    let server = tokio::spawn(async move {
        let app = Router::new().route(
            "/images/generations",
            post(move || {
                let generated_image = generated_image.clone();
                async move {
                    let body = serde_json::json!({
                        "created": 1776971267_u64,
                        "data": [{
                            "b64_json": generated_image
                        }],
                        "usage": {
                            "total_tokens": 100,
                            "input_tokens": 50,
                            "output_tokens": 50,
                            "input_tokens_details": {
                                "text_tokens": 10,
                                "image_tokens": 40
                            }
                        }
                    });
                    let encoded = serde_json::to_vec(&body).expect("json should encode");
                    let chunks = encoded
                        .chunks(4096)
                        .map(Bytes::copy_from_slice)
                        .collect::<Vec<_>>();
                    let chunked_body = stream! {
                        for chunk in chunks {
                            yield Ok::<Bytes, Infallible>(chunk);
                            tokio::task::yield_now().await;
                        }
                    };
                    let mut response = axum::http::Response::new(Body::from_stream(chunked_body));
                    response.headers_mut().insert(
                        header::CONTENT_TYPE,
                        HeaderValue::from_static("application/json"),
                    );
                    response
                }
            }),
        );
        axum::serve(listener, app)
            .await
            .expect("server should start");
    });

    let runtime = DirectSyncExecutionRuntime::new();
    let execution = runtime
        .execute_stream(&ExecutionPlan {
            target: Default::default(),
            request_id: "req-image-sync-bridge".to_string(),
            candidate_id: Some("cand-image-sync-bridge".to_string()),
            provider_name: Some("OpenAI".to_string()),
            provider_id: "provider-1".to_string(),
            endpoint_id: "endpoint-1".to_string(),
            key_id: "key-1".to_string(),
            method: "POST".to_string(),
            url: format!("http://{addr}/images/generations"),
            headers: BTreeMap::new(),
            content_type: None,
            content_encoding: None,
            body: RequestBody::from_json(serde_json::json!({
                "model": "gpt-image-1",
                "prompt": "poster"
            })),
            stream: false,
            client_api_format: "openai:image".to_string(),
            provider_api_format: "openai:image".to_string(),
            model_name: Some("gpt-image-1".into()),
            proxy: None,
            transport_profile: None,
            timeouts: Some(ExecutionTimeouts {
                connect_ms: Some(5_000),
                total_ms: Some(5_000),
                ..ExecutionTimeouts::default()
            }),
        })
        .await
        .expect("stream execution should succeed");

    let frames = build_direct_execution_frame_stream(execution)
        .map(|item| item.expect("frame should encode"))
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .map(|bytes| String::from_utf8(bytes.to_vec()).expect("frame should be utf8"))
        .collect::<Vec<_>>();

    server.abort();

    let header_frame: Value = serde_json::from_str(&frames[0]).expect("headers frame should parse");
    assert_eq!(
        header_frame
            .get("payload")
            .and_then(|payload| payload.get("headers"))
            .and_then(|headers| headers.get("content-type"))
            .and_then(Value::as_str),
        Some("text/event-stream")
    );

    let data_frame = frames
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).expect("frame should parse"))
        .find(|frame| frame.get("type").and_then(Value::as_str) == Some("data"))
        .expect("data frame should exist");
    let bridged_body = base64::engine::general_purpose::STANDARD
        .decode(
            data_frame
                .get("payload")
                .and_then(|payload| payload.get("chunk_b64"))
                .and_then(Value::as_str)
                .expect("chunk_b64 should exist"),
        )
        .expect("data frame should decode");
    let bridged_text = String::from_utf8(bridged_body).expect("bridged body should be utf8");
    assert!(bridged_text.contains("event: image_generation.completed"));
    assert!(bridged_text.contains("\"type\":\"image_generation.completed\""));
    assert!(bridged_text.contains(&format!("\"b64_json\":\"{expected_image}\"")));
    assert!(bridged_text.len() > 32 * 1024);
    assert!(bridged_text.contains("\"total_tokens\":100"));

    let eof_frame = frames
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).expect("frame should parse"))
        .find(|frame| frame.get("type").and_then(Value::as_str) == Some("eof"))
        .expect("eof frame should exist");
    assert_eq!(
        eof_frame
            .get("payload")
            .and_then(|payload| payload.get("summary"))
            .and_then(|summary| summary.get("model"))
            .and_then(Value::as_str),
        Some("gpt-image-1")
    );
    assert_eq!(
        eof_frame
            .get("payload")
            .and_then(|payload| payload.get("summary"))
            .and_then(|summary| summary.get("standardized_usage"))
            .and_then(|usage| usage.get("dimensions"))
            .and_then(|dimensions| dimensions.get("total_tokens"))
            .and_then(Value::as_i64),
        Some(100)
    );
}

#[tokio::test]
async fn direct_execution_frame_stream_sanitizes_local_tunnel_stream_error_message() {
    let state = authenticated_local_tunnel_test_state();
    let tunnel_app = state.tunnel.app_state();
    let (proxy_tx, mut proxy_rx) = aether_runtime_base::bounded_queue(8);
    let (proxy_close_tx, _) = watch::channel(false);
    tunnel_app.hub.register_proxy(Arc::new(
        TunnelProxyConn::new(
            801,
            "node-1".to_string(),
            "Node 1".to_string(),
            proxy_tx,
            proxy_close_tx,
            16,
            2,
        )
        .with_tunnel_generation(LOCAL_TUNNEL_TEST_GENERATION.to_string())
        .with_authenticated_key(LOCAL_TUNNEL_TEST_PSK.to_string()),
    ));

    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-local-stream-error-1".into(),
        candidate_id: Some("cand-local-stream-error-1".into()),
        provider_name: Some("openai".into()),
        provider_id: "prov-1".into(),
        endpoint_id: "ep-1".into(),
        key_id: "key-1".into(),
        method: "POST".into(),
        url: "https://example.com/chat".into(),
        headers: BTreeMap::from([("content-type".into(), "application/json".into())]),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(serde_json::json!({"stream": true})),
        stream: true,
        client_api_format: "openai:chat".into(),
        provider_api_format: "openai:chat".into(),
        model_name: Some("gpt-5".into()),
        proxy: Some(tunnel_proxy_snapshot("http://127.0.0.1:1".to_string())),
        transport_profile: None,
        timeouts: Some(ExecutionTimeouts {
            connect_ms: Some(5_000),
            total_ms: Some(5_000),
            ..ExecutionTimeouts::default()
        }),
    };

    let state_for_task = state.clone();
    let plan_for_task = plan.clone();
    let execution_task = tokio::spawn(async move {
        execute_stream_plan_via_local_tunnel(&state_for_task, &plan_for_task).await
    });

    let request_headers = match recv_tunnel_test_frame(&mut proxy_rx, "headers frame").await {
        Message::Binary(data) => data,
        other => panic!("unexpected message: {other:?}"),
    };
    let request_header = tunnel_protocol::FrameHeader::parse(&request_headers)
        .expect("request header frame should parse");
    assert_eq!(request_header.msg_type, tunnel_protocol::REQUEST_HEADERS);

    let request_body = match recv_tunnel_test_frame(&mut proxy_rx, "body frame").await {
        Message::Binary(data) => data,
        other => panic!("unexpected message: {other:?}"),
    };
    let request_body_header = tunnel_protocol::FrameHeader::parse(&request_body)
        .expect("request body frame should parse");
    assert_eq!(request_body_header.msg_type, tunnel_protocol::REQUEST_BODY);

    let response_meta = tunnel_protocol::ResponseMeta {
        status: 200,
        headers: vec![("content-type".to_string(), "text/event-stream".to_string())],
    };
    let response_payload =
        serde_json::to_vec(&response_meta).expect("response meta should serialize");
    let mut response_headers_frame = tunnel_protocol::encode_frame(
        request_header.stream_id,
        tunnel_protocol::RESPONSE_HEADERS,
        0,
        &response_payload,
    );
    tunnel_app
        .hub
        .handle_proxy_frame(801, &mut response_headers_frame)
        .await;

    let execution = execution_task
        .await
        .expect("execution task should complete")
        .expect("local tunnel execution should resolve")
        .expect("local tunnel execution should be available");

    let frame_task = tokio::spawn(async move {
        build_direct_execution_frame_stream(execution)
            .map(|item| item.expect("frame should encode"))
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .map(|bytes| String::from_utf8(bytes.to_vec()).expect("frame should be utf8"))
            .collect::<Vec<_>>()
    });

    let mut response_body_frame = tunnel_protocol::encode_frame(
        request_header.stream_id,
        tunnel_protocol::RESPONSE_BODY,
        0,
        b"data: hello\n\n",
    );
    tunnel_app
        .hub
        .handle_proxy_frame(801, &mut response_body_frame)
        .await;

    let original_error = "proxy disconnected while forwarding upstream body";
    let mut response_error_frame =
        tunnel_protocol::encode_stream_error(request_header.stream_id, original_error);
    tunnel_app
        .hub
        .handle_proxy_frame(801, &mut response_error_frame)
        .await;

    let frames = frame_task.await.expect("frame task should complete");
    let parsed_frames = frames
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).expect("frame should parse"))
        .collect::<Vec<_>>();

    assert!(
        parsed_frames
            .iter()
            .any(|frame| { frame.get("type").and_then(Value::as_str) == Some("data") }),
        "stream should contain at least one data frame before the error"
    );

    let error_message = parsed_frames
        .iter()
        .find(|frame| frame.get("type").and_then(Value::as_str) == Some("error"))
        .and_then(|frame| frame.get("payload"))
        .and_then(|payload| payload.get("error"))
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
        .expect("error frame should include a message");

    assert_eq!(error_message, UPSTREAM_STREAM_READ_ERROR_MESSAGE);
    assert!(!error_message.contains(original_error));
}

#[tokio::test]
async fn second_local_tunnel_request_works_after_first_completes() {
    let state = authenticated_local_tunnel_test_state();
    let tunnel_app = state.tunnel.app_state();
    let (proxy_tx, mut proxy_rx) = aether_runtime_base::bounded_queue(8);
    let (proxy_close_tx, _) = watch::channel(false);
    tunnel_app.hub.register_proxy(Arc::new(
        TunnelProxyConn::new(
            900,
            "node-1".to_string(),
            "Node 1".to_string(),
            proxy_tx,
            proxy_close_tx,
            16,
            2,
        )
        .with_tunnel_generation(LOCAL_TUNNEL_TEST_GENERATION.to_string())
        .with_authenticated_key(LOCAL_TUNNEL_TEST_PSK.to_string()),
    ));

    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-reuse-1".into(),
        candidate_id: Some("cand-reuse-1".into()),
        provider_name: Some("openai".into()),
        provider_id: "prov-1".into(),
        endpoint_id: "ep-1".into(),
        key_id: "key-1".into(),
        method: "POST".into(),
        url: "https://example.com/chat".into(),
        headers: BTreeMap::from([("content-type".into(), "application/json".into())]),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(serde_json::json!({"stream": true})),
        stream: true,
        client_api_format: "openai:chat".into(),
        provider_api_format: "openai:chat".into(),
        model_name: Some("gpt-5".into()),
        proxy: Some(tunnel_proxy_snapshot("http://127.0.0.1:1".to_string())),
        transport_profile: None,
        timeouts: Some(ExecutionTimeouts {
            connect_ms: Some(5_000),
            total_ms: Some(5_000),
            ..ExecutionTimeouts::default()
        }),
    };

    // --- First request ---
    let state1 = state.clone();
    let plan1 = plan.clone();
    let exec1 =
        tokio::spawn(async move { execute_stream_plan_via_local_tunnel(&state1, &plan1).await });

    // Read request frames from proxy side
    let req1_headers = match recv_tunnel_test_frame(&mut proxy_rx, "req1 headers").await {
        Message::Binary(data) => data,
        other => panic!("unexpected: {other:?}"),
    };
    let req1_header =
        tunnel_protocol::FrameHeader::parse(&req1_headers).expect("req1 header parse");
    let _req1_body = recv_tunnel_test_frame(&mut proxy_rx, "req1 body").await;

    // Simulate proxy response
    let resp_meta = serde_json::to_vec(&tunnel_protocol::ResponseMeta {
        status: 200,
        headers: vec![("content-type".to_string(), "text/event-stream".to_string())],
    })
    .unwrap();
    let mut resp_headers = tunnel_protocol::encode_frame(
        req1_header.stream_id,
        tunnel_protocol::RESPONSE_HEADERS,
        0,
        &resp_meta,
    );
    tunnel_app
        .hub
        .handle_proxy_frame(900, &mut resp_headers)
        .await;

    let execution1 = exec1
        .await
        .expect("task")
        .expect("transport")
        .expect("execution");

    // Consume the body stream fully
    let mut resp1 = match execution1.response {
        DirectUpstreamResponse::LocalTunnel(r) => r,
        _ => panic!("expected local tunnel response"),
    };

    // Send body + STREAM_END
    let mut body_frame = tunnel_protocol::encode_frame(
        req1_header.stream_id,
        tunnel_protocol::RESPONSE_BODY,
        0,
        b"data: hello\n\n",
    );
    tunnel_app
        .hub
        .handle_proxy_frame(900, &mut body_frame)
        .await;
    let mut end_frame =
        tunnel_protocol::encode_frame(req1_header.stream_id, tunnel_protocol::STREAM_END, 0, &[]);
    tunnel_app.hub.handle_proxy_frame(900, &mut end_frame).await;

    // Drain the body
    while let Ok(Some(_)) = resp1.next_chunk().await {}
    drop(resp1);

    // --- Second request ---
    let state2 = state.clone();
    let plan2 = ExecutionPlan {
        request_id: "req-reuse-2".into(),
        candidate_id: Some("cand-reuse-2".into()),
        ..plan.clone()
    };
    let exec2 =
        tokio::spawn(async move { execute_stream_plan_via_local_tunnel(&state2, &plan2).await });

    // Read second request's frames
    let req2_headers = recv_tunnel_test_frame(&mut proxy_rx, "req2 headers").await;
    let req2_data = match req2_headers {
        Message::Binary(data) => data,
        other => panic!("unexpected: {other:?}"),
    };
    let req2_header = tunnel_protocol::FrameHeader::parse(&req2_data).expect("req2 header parse");
    assert_eq!(req2_header.msg_type, tunnel_protocol::REQUEST_HEADERS);

    // Simulate proxy response for second request
    let mut resp2_headers = tunnel_protocol::encode_frame(
        req2_header.stream_id,
        tunnel_protocol::RESPONSE_HEADERS,
        0,
        &resp_meta,
    );
    tunnel_app
        .hub
        .handle_proxy_frame(900, &mut resp2_headers)
        .await;

    let execution2 = exec2
        .await
        .expect("task")
        .expect("transport")
        .expect("second execution should succeed");
    assert_eq!(execution2.status_code, 200);

    // Clean up
    let mut end2 =
        tunnel_protocol::encode_frame(req2_header.stream_id, tunnel_protocol::STREAM_END, 0, &[]);
    tunnel_app.hub.handle_proxy_frame(900, &mut end2).await;
}
