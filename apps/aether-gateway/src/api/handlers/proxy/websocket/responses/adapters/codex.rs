//! Codex-specific extensions for the standard Responses WebSocket session.

use async_trait::async_trait;
use serde_json::{Map, Value};
use std::borrow::Cow;

use super::super::adapter::{
    is_standard_responses_event, ResponsesWebSocketAdapterObservation,
    ResponsesWebSocketDrainDirective, ResponsesWebSocketExclusionIdentity,
    ResponsesWebSocketProtocolAdapter, ResponsesWebSocketRebindSafety,
    ResponsesWebSocketRelayDirective,
};
use crate::api::handlers::proxy::websocket::transport::UpstreamWebSocketErrorCodes;
use crate::execution::orchestration::{
    codex_account_id_from_headers, codex_model_quota_exhaustion_reset_at,
    codex_quota_exhaustion_reset_at, sync_codex_websocket_quota_metadata,
    ResponsesWebSocketAdapter,
};
use crate::execution::serving::AiExecutionDecision;
use crate::infrastructure::clock::current_unix_secs;
use crate::AppState;

const CODEX_WEBSOCKET_LOG_TARGET: &str = "aether_gateway::handlers::proxy::codex_ws";
const CODEX_WEBSOCKET_RATE_LIMITS_REPORT_CONTEXT_FIELD: &str = "codex_websocket_rate_limits";

const CODEX_UPSTREAM_WEBSOCKET_ERRORS: UpstreamWebSocketErrorCodes = UpstreamWebSocketErrorCodes {
    upstream_url_missing: "codex_upstream_url_missing",
    upstream_url_invalid: "codex_upstream_url_invalid",
    frontdoor_self_loop: "codex_websocket_frontdoor_self_loop",
    headers_invalid: "codex_websocket_headers_invalid",
    client_build_failed: "codex_websocket_client_build_failed",
    proxy_invalid: "codex_websocket_proxy_invalid",
    tunnel_proxy_unsupported: "codex_websocket_tunnel_proxy_unsupported",
    handshake_failed: "codex_websocket_handshake_failed",
    upgrade_rejected: "codex_websocket_upgrade_rejected",
    upgrade_failed: "codex_websocket_upgrade_failed",
};

pub(crate) static CODEX_RESPONSES_WEBSOCKET_ADAPTER: CodexResponsesWebSocketAdapter =
    CodexResponsesWebSocketAdapter;

pub(crate) struct CodexResponsesWebSocketAdapter;

#[async_trait]
impl ResponsesWebSocketProtocolAdapter for CodexResponsesWebSocketAdapter {
    fn kind(&self) -> ResponsesWebSocketAdapter {
        ResponsesWebSocketAdapter::Codex
    }

    fn upstream_errors(&self) -> UpstreamWebSocketErrorCodes {
        CODEX_UPSTREAM_WEBSOCKET_ERRORS
    }

    fn decorate_turn_report_context(&self, report_context: &mut Option<Value>, event: &Value) {
        let Some(rate_limits) = parse_codex_rate_limits(event) else {
            return;
        };
        let context = report_context.get_or_insert_with(|| Value::Object(Map::new()));
        let Some(context) = context.as_object_mut() else {
            return;
        };
        context.insert(
            CODEX_WEBSOCKET_RATE_LIMITS_REPORT_CONTEXT_FIELD.to_string(),
            rate_limits,
        );
    }

    fn observes_upstream_events(&self) -> bool {
        true
    }

    fn rebind_safety_for_upstream_event(&self, event: &Value) -> ResponsesWebSocketRebindSafety {
        let mut saw_event = false;
        if event.get("type").and_then(Value::as_str).is_some() {
            saw_event = true;
            let safety = codex_direct_rebind_safety(event);
            if matches!(safety, ResponsesWebSocketRebindSafety::Unsafe { .. }) {
                return safety;
            }
        }
        match event.get("chunks") {
            Some(Value::Array(chunks)) => {
                for chunk in chunks {
                    saw_event = true;
                    let safety = codex_direct_rebind_safety(chunk);
                    if matches!(safety, ResponsesWebSocketRebindSafety::Unsafe { .. }) {
                        return safety;
                    }
                }
            }
            Some(_) => {
                return ResponsesWebSocketRebindSafety::Unsafe {
                    reason: "unrecognized_upstream_event",
                };
            }
            None => {}
        }
        if saw_event {
            ResponsesWebSocketRebindSafety::Safe
        } else {
            ResponsesWebSocketRebindSafety::Unsafe {
                reason: "unrecognized_upstream_event",
            }
        }
    }

    fn relay_directive_for_upstream_event<'a>(
        &self,
        event: &'a Value,
    ) -> ResponsesWebSocketRelayDirective<'a> {
        codex_relay_directive(event)
    }

    fn observe_upstream_event(
        &self,
        event: &Value,
    ) -> Option<ResponsesWebSocketAdapterObservation> {
        let rate_limits = parse_codex_rate_limits(event)?;
        let account_exhausted =
            aether_admin::provider::quota::codex_rate_limit_metadata_exhausted(&rate_limits);
        let active_limit_exhausted =
            aether_admin::provider::quota::codex_websocket_response_has_usage_limit_error(event);
        let now_unix_secs = current_unix_secs();
        let scoped_reset_at = if account_exhausted {
            codex_quota_exhaustion_reset_at(&rate_limits, now_unix_secs)
        } else {
            codex_model_quota_exhaustion_reset_at(&rate_limits, now_unix_secs)
        };
        let retry_exclusion_until_unix_secs = active_limit_exhausted
            .then(|| {
                aether_admin::provider::quota::codex_websocket_usage_limit_reset_at(
                    event,
                    now_unix_secs,
                )
            })
            .flatten()
            .or(scoped_reset_at);
        Some(ResponsesWebSocketAdapterObservation {
            drain: (account_exhausted || active_limit_exhausted).then_some(
                ResponsesWebSocketDrainDirective {
                    error_code: if account_exhausted {
                        "codex_account_quota_exhausted"
                    } else {
                        "codex_active_limit_exhausted"
                    },
                    retry_current_turn: true,
                    retry_exclusion_until_unix_secs,
                },
            ),
            quota_metadata: Some(rate_limits),
        })
    }

    fn exhaustion_exclusion_identity(
        &self,
        decision: &AiExecutionDecision,
    ) -> Option<ResponsesWebSocketExclusionIdentity> {
        Some(ResponsesWebSocketExclusionIdentity {
            account_id: codex_account_id_from_headers(&decision.provider_request_headers)
                .map(str::to_string),
        })
    }

    async fn persist_upstream_observation(
        &self,
        state: &AppState,
        trace_id: &str,
        report_context: Option<&Value>,
        observation: ResponsesWebSocketAdapterObservation,
    ) {
        let Some(rate_limits) = observation.quota_metadata else {
            return;
        };
        if let Err(error) =
            sync_codex_websocket_quota_metadata(state, report_context, rate_limits).await
        {
            tracing::warn!(
                target: CODEX_WEBSOCKET_LOG_TARGET,
                event_name = "codex_websocket_quota_sync_failed",
                log_type = "ops",
                transport = "websocket",
                websocket = true,
                trace_id = %trace_id,
                error = ?error,
                "gateway failed to persist Codex WebSocket quota metadata"
            );
        }
    }
}

fn codex_direct_rebind_safety(event: &Value) -> ResponsesWebSocketRebindSafety {
    let event_type = event
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if matches!(event_type, "codex.rate_limits" | "codex.response.metadata") {
        // Codex emits these as pre-response advisory metadata. They do
        // not create a public `response.*` object, so a replacement
        // upstream can safely emit its own current snapshot.
        return ResponsesWebSocketRebindSafety::Safe;
    }
    if event_type == "error"
        && event.pointer("/error/type").and_then(Value::as_str) == Some("usage_limit_reached")
        && parse_codex_rate_limits(event).is_some()
    {
        // This terminal quota event has not been relayed yet. It can trigger
        // one transparent attempt on another key as long as no earlier public
        // response event made the logical turn unsafe. If replanning fails,
        // the connection layer forwards this exact upstream error instead of
        // manufacturing a gateway continuation error.
        return ResponsesWebSocketRebindSafety::Safe;
    }
    let reason = if is_standard_responses_event(event) {
        "standard_response_event"
    } else {
        "unrecognized_upstream_event"
    };
    ResponsesWebSocketRebindSafety::Unsafe { reason }
}

fn codex_relay_directive(event: &Value) -> ResponsesWebSocketRelayDirective<'_> {
    match event.get("chunks") {
        Some(Value::Array(chunks)) if is_explicit_codex_batch_envelope(event) => {
            let public_events = chunks
                .iter()
                .filter_map(codex_public_event)
                .collect::<Vec<_>>();
            if public_events.is_empty() {
                ResponsesWebSocketRelayDirective::SuppressProviderPrivate
            } else {
                ResponsesWebSocketRelayDirective::ForwardEvents(public_events)
            }
        }
        // A malformed or future shape is not proven private. Preserve it
        // opaquely rather than guessing at a provider schema.
        Some(_) => ResponsesWebSocketRelayDirective::ForwardOriginal,
        None if is_codex_private_leaf_event(event) => match codex_public_event(event) {
            Some(projected) => ResponsesWebSocketRelayDirective::ForwardEvents(vec![projected]),
            None => ResponsesWebSocketRelayDirective::SuppressProviderPrivate,
        },
        None => ResponsesWebSocketRelayDirective::ForwardOriginal,
    }
}

fn codex_public_event(event: &Value) -> Option<Cow<'_, Value>> {
    if !is_codex_private_leaf_event(event) {
        return Some(Cow::Borrowed(event));
    }
    if event.get("type").and_then(Value::as_str) != Some("codex.response.metadata") {
        // 配额属于选中的上游账户，不能代表网关用户配额；仅交给
        // 账户级熔断和持久化路径处理。
        return None;
    }
    let headers = event.get("headers")?.as_object()?;
    let public_headers: Map<String, Value> = headers
        .iter()
        .filter_map(|(name, value)| {
            let name = name.to_ascii_lowercase();
            if matches!(
                name.as_str(),
                "x-models-etag"
                    | "x-codex-turn-state"
                    | "openai-model"
                    | "x-codex-safety-buffering-enabled"
                    | "x-codex-safety-buffering-faster-model"
            ) && value.as_str().is_some()
            {
                Some((name, value.clone()))
            } else {
                None
            }
        })
        .collect();
    if public_headers.is_empty() {
        return None;
    }
    Some(Cow::Owned(serde_json::json!({
        "type": "codex.response.metadata", "headers": public_headers
    })))
}

/// Recognizes only Codex's private batch container. A type-less object must
/// contain exactly `chunks`; unknown siblings could be future public protocol
/// data and therefore force opaque forwarding. A named Codex private root may
/// carry provider metadata alongside its chunks and is safe to peel.
fn is_explicit_codex_batch_envelope(event: &Value) -> bool {
    if is_codex_private_event_type(event) {
        return true;
    }
    event.as_object().is_some_and(|object| {
        object.len() == 1
            && object.contains_key("chunks")
            && event.get("type").and_then(Value::as_str).is_none()
    })
}

fn is_codex_private_leaf_event(event: &Value) -> bool {
    is_codex_private_event_type(event) && event.get("chunks").is_none()
}

fn is_codex_private_event_type(event: &Value) -> bool {
    matches!(
        event.get("type").and_then(Value::as_str),
        Some("codex.rate_limits" | "codex.response.metadata")
    )
}

fn parse_codex_rate_limits(event: &Value) -> Option<Value> {
    aether_admin::provider::quota::parse_codex_websocket_rate_limits_response(
        event,
        current_unix_secs(),
    )
}

#[cfg(test)]
mod tests;
