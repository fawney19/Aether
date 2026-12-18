//! Standard contract planning surface.
//!
//! This groups the standard planning surface in one place:
//! request-side conversion, matrix registry, and decision payload builders.

use crate::execution::serving::GatewayControlDecision;
use crate::{AiExecutionDecision, AppState, GatewayError};

mod claude;
mod codex;
mod deepseek;
mod family;
mod gemini;
mod normalize;
mod openai;

pub(crate) use self::codex::{
    apply_codex_openai_responses_special_body_edits, apply_codex_openai_special_headers,
    codex_model_capabilities_for_transport,
};
pub(crate) use self::deepseek::{
    apply_deepseek_tool_call_thinking_compat, is_deepseek_provider,
    openai_responses_reasoning_replay_policy,
};
pub(crate) use self::family::{
    build_local_stream_attempt_source, build_local_stream_plan_and_reports,
    build_local_sync_attempt_source, build_local_sync_plan_and_reports,
};
pub(crate) use self::normalize::{
    build_cross_format_openai_chat_request_body, build_cross_format_openai_chat_upstream_url,
    build_cross_format_openai_responses_request_body,
    build_cross_format_openai_responses_request_body_with_codex_model_capabilities,
    build_cross_format_openai_responses_upstream_url, build_local_openai_chat_request_body,
    build_local_openai_chat_upstream_url, build_local_openai_responses_request_body,
    build_local_openai_responses_request_body_with_codex_model_capabilities,
    build_local_openai_responses_request_body_with_codex_model_capabilities_for_websocket_continuation,
    build_local_openai_responses_upstream_url, validate_final_openai_provider_request,
};
pub(crate) use self::openai::{
    build_local_openai_chat_stream_attempt_source_for_kind,
    build_local_openai_chat_stream_plan_and_reports_for_kind,
    build_local_openai_chat_sync_attempt_source_for_kind,
    build_local_openai_chat_sync_plan_and_reports_for_kind,
    build_local_openai_responses_stream_attempt_source_for_kind,
    build_local_openai_responses_stream_plan_and_reports_for_kind,
    build_local_openai_responses_sync_attempt_source_for_kind,
    build_local_openai_responses_sync_plan_and_reports_for_kind, copy_request_number_field,
    copy_request_number_field_as, map_openai_reasoning_effort_to_claude_output,
    map_openai_reasoning_effort_to_gemini_budget, maybe_build_responses_websocket_decision,
    maybe_build_stream_local_decision_payload,
    maybe_build_stream_local_openai_responses_decision_payload,
    maybe_build_sync_local_decision_payload,
    maybe_build_sync_local_openai_embedding_decision_payload,
    maybe_build_sync_local_openai_responses_decision_payload, parse_openai_stop_sequences,
    resolve_openai_chat_max_tokens, set_local_openai_chat_execution_exhausted_diagnostic,
    value_as_u64, ResponsesWebSocketBodyNormalization, ResponsesWebSocketDecision,
    ResponsesWebSocketPinnedCandidate,
};
pub(crate) use crate::execution::serving::normalize_standard_request_to_openai_chat_request;
pub(crate) use crate::execution::serving::{
    build_core_error_body_for_client_format, request_conversion_kind,
    request_conversion_transport_supported, sync_chat_response_conversion_kind,
    sync_cli_response_conversion_kind, RequestConversionKind, SyncChatResponseConversionKind,
    SyncCliResponseConversionKind,
};
pub(crate) use crate::execution::serving::{
    build_standard_request_body, build_standard_request_body_with_model_directives,
    build_standard_request_body_with_model_directives_and_request_headers_and_reasoning_replay_policy,
    convert_openai_chat_request_to_claude_request, convert_openai_chat_request_to_gemini_request,
    convert_openai_chat_request_to_openai_responses_request, extract_openai_text_content,
    normalize_openai_responses_request_to_openai_chat_request, parse_openai_tool_result_content,
};
pub(crate) use aether_ai_serving::{
    openai_provider_request_contract_failure_extra_data, request_body_build_failure_extra_data,
    request_conversion_failure_extra_data, same_format_provider_request_body_failure_extra_data,
};

pub(crate) fn build_standard_upstream_url(
    parts: &http::request::Parts,
    transport: &crate::execution::serving::GatewayProviderTransportSnapshot,
    mapped_model: &str,
    provider_api_format: &str,
    upstream_is_stream: bool,
    provider_request_body: Option<&serde_json::Value>,
) -> Option<String> {
    crate::execution::serving::build_provider_transport_request_url_for_request_body(
        transport,
        provider_api_format,
        Some(mapped_model),
        upstream_is_stream,
        parts.uri.query(),
        None,
        None,
        provider_request_body,
    )
}

pub(crate) async fn maybe_build_sync_local_standard_decision_payload(
    state: &AppState,
    parts: &http::request::Parts,
    trace_id: &str,
    decision: &GatewayControlDecision,
    body_json: &serde_json::Value,
    plan_kind: &str,
) -> Result<Option<AiExecutionDecision>, GatewayError> {
    if let Some(payload) = self::openai::maybe_build_sync_local_openai_embedding_decision_payload(
        state, parts, trace_id, decision, body_json, plan_kind,
    )
    .await?
    {
        return Ok(Some(payload));
    }

    if let Some(payload) = self::claude::maybe_build_sync_local_claude_decision_payload(
        state, parts, trace_id, decision, body_json, plan_kind,
    )
    .await?
    {
        return Ok(Some(payload));
    }

    self::gemini::maybe_build_sync_local_gemini_decision_payload(
        state, parts, trace_id, decision, body_json, plan_kind,
    )
    .await
}

pub(crate) async fn maybe_build_stream_local_standard_decision_payload(
    state: &AppState,
    parts: &http::request::Parts,
    trace_id: &str,
    decision: &GatewayControlDecision,
    body_json: &serde_json::Value,
    plan_kind: &str,
) -> Result<Option<AiExecutionDecision>, GatewayError> {
    if let Some(payload) = self::claude::maybe_build_stream_local_claude_decision_payload(
        state, parts, trace_id, decision, body_json, plan_kind,
    )
    .await?
    {
        return Ok(Some(payload));
    }

    self::gemini::maybe_build_stream_local_gemini_decision_payload(
        state, parts, trace_id, decision, body_json, plan_kind,
    )
    .await
}

#[cfg(test)]
mod tests;
