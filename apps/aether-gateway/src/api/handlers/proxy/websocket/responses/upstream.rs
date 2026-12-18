//! Physical upstream WebSocket binding and transport helpers.

use std::time::Duration;

use serde_json::Value;
use wreq::ws::message::Message as WreqWsMessage;

use super::adapter::ResponsesWebSocketProtocolAdapter;
use super::binding::{UpstreamBindingIdentity, UpstreamBindingIdentityError};
use super::plan_admission::responses_websocket_plan_permit_is_healthy;
use super::redaction::ResponsesWebSocketRedactionRestorer;
use super::request::{planned_request_uses_codex_responses_lite, planned_response_create_event};
use super::state::{
    BoundResponsesConnection, ContinuationResponseIds, ExhaustedResponsesWebSocketExclusions,
};
use super::turn::UpstreamRequestState;
use super::turn_state::ResponsesTurnState;
use crate::api::handlers::proxy::websocket::session::RESPONSES_WEBSOCKET_SESSION_LIMITS;
use crate::api::handlers::proxy::websocket::transport::{
    close_upstream_socket, connect_upstream_websocket, feed_upstream_message,
    flush_upstream_messages, WebSocketWriteError,
};
use crate::execution::serving::{AiExecutionDecision, ResponsesWebSocketBodyNormalization};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResponsesWebSocketUpstreamSendError {
    PlanUsagePermitLost,
    Transport(WebSocketWriteError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResponsesWebSocketUpstreamBindError {
    PlanUsagePermitLost,
    Transport(&'static str),
}

/// 上游 WebSocket 握手的默认绝对 deadline（30 秒）。
/// 覆盖 DNS → TCP connect → TLS → HTTP 101 Upgrade → 发送首条 event 的完整链路。
/// 如果 decision 配置了更短的 first_byte_ms 或 total_ms，取其与此值的较小者。
const DEFAULT_UPSTREAM_HANDSHAKE_DEADLINE_MS: u64 = 30_000;

/// 从 decision.timeouts 推导实际 handshake 绝对 deadline。
/// 取 first_byte_ms / total_ms / DEFAULT 三者中的最小正值。
pub(super) fn resolve_upstream_handshake_deadline(decision: &AiExecutionDecision) -> Duration {
    let mut deadline_ms = DEFAULT_UPSTREAM_HANDSHAKE_DEADLINE_MS;
    if let Some(timeouts) = decision.timeouts.as_ref() {
        if let Some(first_byte_ms) = timeouts.first_byte_ms.filter(|v| *v > 0) {
            deadline_ms = deadline_ms.min(first_byte_ms);
        }
        if let Some(total_ms) = timeouts.total_ms.filter(|v| *v > 0) {
            deadline_ms = deadline_ms.min(total_ms);
        }
    }
    Duration::from_millis(deadline_ms)
}

pub(super) async fn bind_responses_upstream<F>(
    decision: &AiExecutionDecision,
    normalization: ResponsesWebSocketBodyNormalization,
    initial_event: &Value,
    adapter: &'static dyn ResponsesWebSocketProtocolAdapter,
    plan_usage_permit: Option<&aether_runtime_base::AdmissionPermit>,
    record_upstream_request_state: F,
) -> Result<BoundResponsesConnection, ResponsesWebSocketUpstreamBindError>
where
    F: FnMut(UpstreamRequestState),
{
    // 绝对 deadline：从此刻起必须在限定时间内完成握手 + 首条事件发送，
    // 防止慢 TLS / 慢 HTTP Upgrade 无限占用 connection permit。
    let handshake_deadline = resolve_upstream_handshake_deadline(decision);
    tokio::time::timeout(
        handshake_deadline,
        bind_responses_upstream_inner(
            decision,
            normalization,
            initial_event,
            adapter,
            plan_usage_permit,
            record_upstream_request_state,
        ),
    )
    .await
    .map_err(|_| {
        ResponsesWebSocketUpstreamBindError::Transport(
            "responses_websocket_upstream_handshake_timeout",
        )
    })?
}

/// 实际执行握手 + 首条事件发送的内部函数，由外层 timeout 包裹。
async fn bind_responses_upstream_inner<F>(
    decision: &AiExecutionDecision,
    normalization: ResponsesWebSocketBodyNormalization,
    initial_event: &Value,
    adapter: &'static dyn ResponsesWebSocketProtocolAdapter,
    plan_usage_permit: Option<&aether_runtime_base::AdmissionPermit>,
    record_upstream_request_state: F,
) -> Result<BoundResponsesConnection, ResponsesWebSocketUpstreamBindError>
where
    F: FnMut(UpstreamRequestState),
{
    let binding_identity =
        UpstreamBindingIdentity::from_decision(adapter, decision).map_err(|error| {
            ResponsesWebSocketUpstreamBindError::Transport(match error {
                UpstreamBindingIdentityError::MissingUpstreamUrl => {
                    adapter.upstream_errors().upstream_url_missing
                }
                UpstreamBindingIdentityError::InvalidUpstreamUrl => {
                    adapter.upstream_errors().upstream_url_invalid
                }
                UpstreamBindingIdentityError::InvalidHandshakeHeaders => {
                    adapter.upstream_errors().headers_invalid
                }
            })
        })?;
    let mut upstream = connect_upstream_websocket(
        decision,
        RESPONSES_WEBSOCKET_SESSION_LIMITS,
        adapter.upstream_errors(),
    )
    .await
    .map_err(ResponsesWebSocketUpstreamBindError::Transport)?;
    let first_event = planned_response_create_event(decision, &normalization, initial_event)
        .map_err(ResponsesWebSocketUpstreamBindError::Transport)?;
    send_responses_websocket_upstream_message(
        &mut upstream.socket,
        WreqWsMessage::text(first_event),
        plan_usage_permit,
        record_upstream_request_state,
    )
    .await
    .map_err(|error| match error {
        ResponsesWebSocketUpstreamSendError::PlanUsagePermitLost => {
            ResponsesWebSocketUpstreamBindError::PlanUsagePermitLost
        }
        ResponsesWebSocketUpstreamSendError::Transport(_) => {
            ResponsesWebSocketUpstreamBindError::Transport(
                "responses_websocket_initial_send_failed",
            )
        }
    })?;

    let client_model = initial_event
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(ResponsesWebSocketUpstreamBindError::Transport(
            "responses_websocket_model_missing",
        ))?
        .to_string();
    let provider_model = decision
        .provider_request_body
        .as_ref()
        .and_then(|body| body.get("model"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            decision
                .mapped_model
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
        })
        .ok_or(ResponsesWebSocketUpstreamBindError::Transport(
            "responses_websocket_mapped_model_missing",
        ))?
        .to_string();

    let responses_lite_static_config =
        planned_request_uses_codex_responses_lite(decision, &normalization).then(|| {
            super::request::ResponsesLiteStaticConfig::from_response_create(initial_event)
        });

    Ok(BoundResponsesConnection {
        upstream: Some(upstream.socket),
        adapter,
        client_model,
        provider_model,
        decision_template: decision.clone(),
        body_normalization: normalization,
        responses_lite_static_config,
        binding_identity,
        continuation_response_ids: ContinuationResponseIds::default(),
        // 首条 response.create 已经发出，但这一轮的 logical turn 和 attempt 由调用方
        // 通过 `ResponsesTurnState::begin` 装上：绑定本身不持有记账状态。
        turn_state: ResponsesTurnState::Idle,
        // 同理，这一轮的 mask session 也由调用方登记：绑定看不到脱敏链路。
        redaction_restorer: ResponsesWebSocketRedactionRestorer::default(),
        next_turn_index: 2,
        upstream_response_headers: upstream.response_headers,
        pending_adapter_drain: None,
        pending_adapter_observation: None,
        exhausted_exclusions: ExhaustedResponsesWebSocketExclusions::default(),
        pending_turn_finalization: None,
    })
}

pub(super) async fn send_responses_websocket_upstream_message<F>(
    upstream: &mut wreq::ws::WebSocket,
    message: WreqWsMessage,
    plan_usage_permit: Option<&aether_runtime_base::AdmissionPermit>,
    record_upstream_request_state: F,
) -> Result<(), ResponsesWebSocketUpstreamSendError>
where
    F: FnMut(UpstreamRequestState),
{
    let mut record_upstream_request_state = record_upstream_request_state;
    if !responses_websocket_plan_permit_is_healthy(plan_usage_permit) {
        return Err(ResponsesWebSocketUpstreamSendError::PlanUsagePermitLost);
    }
    feed_upstream_message(upstream, message)
        .await
        .map_err(ResponsesWebSocketUpstreamSendError::Transport)?;
    // No await between successful start_send and the state transition: an
    // outer supervisor cannot cancel this attempt in the ambiguity window.
    record_upstream_request_state(UpstreamRequestState::PossiblySent);
    flush_upstream_messages(upstream)
        .await
        .map_err(ResponsesWebSocketUpstreamSendError::Transport)?;
    record_upstream_request_state(UpstreamRequestState::Sent);
    Ok(())
}

#[cfg(test)]
async fn complete_responses_websocket_upstream_send<Q, F, R>(
    queue: Q,
    flush: F,
    plan_usage_permit: Option<&aether_runtime_base::AdmissionPermit>,
    mut record_upstream_request_state: R,
) -> Result<(), ResponsesWebSocketUpstreamSendError>
where
    Q: std::future::Future<Output = Result<(), WebSocketWriteError>>,
    F: std::future::Future<Output = Result<(), WebSocketWriteError>>,
    R: FnMut(UpstreamRequestState),
{
    // Concurrency lease health is an admission condition, so check it before
    // the socket writer is polled. Once polling begins, SinkExt::send may have
    // completed start_send while still waiting for flush; cancelling it at
    // that point cannot prove the provider did not receive response.create.
    if !responses_websocket_plan_permit_is_healthy(plan_usage_permit) {
        return Err(ResponsesWebSocketUpstreamSendError::PlanUsagePermitLost);
    }
    queue
        .await
        .map_err(ResponsesWebSocketUpstreamSendError::Transport)?;
    // No await between successful start_send and the state transition: an
    // outer supervisor cannot cancel this attempt in the ambiguity window.
    record_upstream_request_state(UpstreamRequestState::PossiblySent);
    flush
        .await
        .map_err(ResponsesWebSocketUpstreamSendError::Transport)?;
    record_upstream_request_state(UpstreamRequestState::Sent);
    Ok(())
}

pub(super) async fn receive_optional_upstream(
    upstream: &mut Option<wreq::ws::WebSocket>,
) -> Option<Result<WreqWsMessage, ()>> {
    match upstream.as_mut() {
        Some(upstream) => upstream.recv().await.map(|message| message.map_err(|_| ())),
        None => std::future::pending().await,
    }
}

pub(super) async fn close_bound_upstream(bound: &mut BoundResponsesConnection) {
    if let Some(mut upstream) = bound.upstream.take() {
        close_upstream_socket(&mut upstream, None).await;
    }
}

pub(super) fn decision_reuses_bound_upstream(
    bound: &BoundResponsesConnection,
    adapter: &'static dyn ResponsesWebSocketProtocolAdapter,
    decision: &AiExecutionDecision,
) -> bool {
    bound.upstream.is_some()
        && UpstreamBindingIdentity::from_decision(adapter, decision)
            .map(|identity| bound.binding_identity == identity)
            .unwrap_or(false)
}

pub(super) fn decision_bound_upstream_change_fields(
    bound: &BoundResponsesConnection,
    adapter: &'static dyn ResponsesWebSocketProtocolAdapter,
    decision: &AiExecutionDecision,
) -> Vec<String> {
    if bound.upstream.is_none() {
        return vec!["upstream_socket".to_string()];
    }
    match UpstreamBindingIdentity::from_decision(adapter, decision) {
        Ok(identity) => bound.binding_identity.changed_field_names(&identity),
        Err(_) => vec!["binding_identity_invalid".to_string()],
    }
}

#[cfg(test)]
mod tests;
