use serde_json::json;
use tracing::debug;

use crate::execution::serving::build_request_trace_proxy_value;
use crate::execution::serving::planner::decision_input::apply_provider_request_routing_policy_to_decision_with_websocket_mode;
use crate::execution::serving::planner::report_context::{
    build_local_execution_report_context, insert_native_client_envelope_name,
    insert_provider_stream_event_api_format, mark_chat_pii_redaction,
    LocalExecutionReportContextParts,
};
use crate::execution::serving::planner::spec_metadata::local_openai_responses_spec_metadata;
use crate::execution::serving::planner::{
    build_ai_execution_decision_response, resolve_transport_request_encoding_policy,
    AiExecutionDecisionResponseParts,
};
use crate::execution::serving::transport::{
    resolve_transport_execution_timeouts, resolve_transport_profile,
};
use crate::{
    append_execution_contract_fields_to_value, append_local_failover_policy_to_value,
    AiExecutionDecision, AppState, GatewayError,
};

use super::request::{
    resolve_local_openai_responses_candidate_payload_parts,
    resolve_local_openai_responses_candidate_payload_parts_with_websocket_mode,
};
use super::support::{LocalOpenAiResponsesCandidateAttempt, LocalOpenAiResponsesDecisionInput};
use super::LocalOpenAiResponsesSpec;

pub(crate) async fn maybe_build_local_openai_responses_decision_payload_for_candidate(
    state: &AppState,
    parts: &http::request::Parts,
    trace_id: &str,
    body_json: &serde_json::Value,
    input: &LocalOpenAiResponsesDecisionInput,
    attempt: LocalOpenAiResponsesCandidateAttempt,
    spec: LocalOpenAiResponsesSpec,
) -> Result<Option<AiExecutionDecision>, GatewayError> {
    maybe_build_local_openai_responses_decision_payload_for_candidate_with_websocket_mode(
        state, parts, trace_id, body_json, input, attempt, spec, false,
    )
    .await
}

/// Builds a candidate payload for a pinned WebSocket turn without changing
/// the ordinary HTTP/plan-builder path. The explicit mode is carried all the
/// way to body normalization because a JSON `type` field is not a reliable
/// transport discriminator once body rules and conversions have run.
pub(crate) async fn maybe_build_local_openai_responses_decision_payload_for_candidate_with_websocket_mode(
    state: &AppState,
    parts: &http::request::Parts,
    trace_id: &str,
    body_json: &serde_json::Value,
    input: &LocalOpenAiResponsesDecisionInput,
    attempt: LocalOpenAiResponsesCandidateAttempt,
    spec: LocalOpenAiResponsesSpec,
    websocket_continuation: bool,
) -> Result<Option<AiExecutionDecision>, GatewayError> {
    let spec_metadata = local_openai_responses_spec_metadata(spec);
    let attempt_identity = attempt.attempt_identity();
    let LocalOpenAiResponsesCandidateAttempt {
        eligible,
        candidate_index,
        candidate_id,
        ..
    } = attempt;
    let resolved = if websocket_continuation {
        resolve_local_openai_responses_candidate_payload_parts_with_websocket_mode(
            state,
            parts,
            trace_id,
            body_json,
            input,
            &eligible,
            candidate_index,
            &candidate_id,
            spec,
            true,
        )
        .await?
    } else {
        resolve_local_openai_responses_candidate_payload_parts(
            state,
            parts,
            trace_id,
            body_json,
            input,
            &eligible,
            candidate_index,
            &candidate_id,
            spec,
        )
        .await?
    };
    let Some(resolved) = resolved else {
        return Ok(None);
    };
    let candidate = &eligible.candidate;
    let original_request_body_json = if resolved.request_redacted {
        Some(&resolved.provider_request_body)
    } else {
        Some(body_json)
    };

    let prompt_cache_key = resolved
        .provider_request_body
        .get("prompt_cache_key")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    let proxy = state
        .resolve_transport_proxy_snapshot_with_tunnel_affinity(&resolved.transport)
        .await;
    let transport_profile = resolved
        .transport_profile
        .clone()
        .or_else(|| resolve_transport_profile(&resolved.transport));
    let timeouts = resolve_transport_execution_timeouts(&resolved.transport);
    let mut extra_fields = serde_json::Map::new();
    if let Some(proxy_value) =
        build_request_trace_proxy_value(Some(&resolved.transport), proxy.as_ref())
    {
        extra_fields.insert("proxy".to_string(), proxy_value);
    }
    if let Some(envelope_name) = resolved.envelope_name {
        extra_fields.insert("envelope_name".to_string(), json!(envelope_name));
        insert_native_client_envelope_name(&mut extra_fields, envelope_name, parts.uri.path());
    }
    if let Some(image_request_summary) = resolved.image_request_summary.as_ref() {
        extra_fields.insert("image_request".to_string(), image_request_summary.clone());
    }
    if resolved
        .provider_api_format
        .eq_ignore_ascii_case("openai:image")
        && resolved
            .transport
            .provider
            .provider_type
            .trim()
            .eq_ignore_ascii_case("chatgpt_web")
    {
        extra_fields.insert("chatgpt_web_image".to_string(), json!(true));
    }
    insert_provider_stream_event_api_format(
        &mut extra_fields,
        resolved.transport.provider.provider_type.as_str(),
    );
    let effective_headers = input.effective_headers(&parts.headers);
    mark_chat_pii_redaction(&mut extra_fields, parts, resolved.request_redacted);
    let report_context = append_local_failover_policy_to_value(
        append_execution_contract_fields_to_value(
            build_local_execution_report_context(LocalExecutionReportContextParts {
                auth_context: &input.auth_context,
                request_id: trace_id,
                candidate_id: &candidate_id,
                attempt_identity,
                model: &input.requested_model,
                provider_name: &resolved.transport.provider.name,
                provider_id: &candidate.provider_id,
                endpoint_id: &candidate.endpoint_id,
                key_id: &candidate.key_id,
                key_name: Some(&candidate.key_name),
                model_id: Some(&candidate.model_id),
                global_model_id: Some(&candidate.global_model_id),
                global_model_name: Some(&candidate.global_model_name),
                provider_api_format: &resolved.provider_api_format,
                client_api_format: spec_metadata.api_format,
                mapped_model: Some(&resolved.mapped_model),
                candidate_group_id: eligible.orchestration.candidate_group_id.as_deref(),
                pool_key_lease: eligible.orchestration.pool_key_lease.as_ref(),
                ranking: eligible.ranking.as_ref(),
                upstream_url: Some(&resolved.upstream_url),
                header_rules: resolved.transport.endpoint.header_rules.as_ref(),
                body_rules: resolved.transport.endpoint.body_rules.as_ref(),
                provider_request_method: Some(serde_json::Value::Null),
                provider_request_headers: Some(&resolved.provider_request_headers),
                original_headers: effective_headers,
                request_path: Some(parts.uri.path()),
                request_query_string: parts.uri.query(),
                request_origin: Some(crate::execution::serving::request_origin_from_parts(parts)),
                original_request_body_json,
                original_request_body_base64: None,
                client_session_affinity: input.client_session_affinity.as_ref(),
                routing_policy: input.routing_policy.as_ref(),
                scheduler_affinity_epoch: eligible.orchestration.scheduler_affinity_epoch,
                sticky_key_attempts: eligible.orchestration.sticky_key_attempts,
                client_requested_stream: body_json
                    .get("stream")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                upstream_is_stream: resolved.upstream_is_stream,
                has_envelope: resolved.envelope_name.is_some(),
                needs_conversion: matches!(
                    resolved.conversion_mode,
                    crate::execution::serving::ConversionMode::Bidirectional
                ),
                extra_fields,
            }),
            resolved.execution_strategy,
            resolved.conversion_mode,
            spec_metadata.api_format,
            candidate.endpoint_api_format.as_str(),
        ),
        &resolved.transport,
    );

    let log_request_query = parts
        .uri
        .query()
        .and_then(crate::execution::serving::api::sanitize_request_query_string);
    debug!(
        event_name = "local_openai_responses_decision_payload_built",
        log_type = "debug",
        trace_id = %trace_id,
        candidate_id = %candidate_id,
        candidate_index,
        provider_name = %resolved.transport.provider.name,
        provider_id = %candidate.provider_id,
        endpoint_id = %candidate.endpoint_id,
        key_id = %candidate.key_id,
        decision_kind = spec_metadata.decision_kind,
        execution_strategy = resolved.execution_strategy.as_str(),
        conversion_mode = resolved.conversion_mode.as_str(),
        client_api_format = spec_metadata.api_format,
        provider_api_format = %resolved.provider_api_format,
        request_path = %parts.uri.path(),
        request_path_and_query = %crate::execution::serving::pure::sanitize_request_path_and_query(
            parts.uri.path(),
            parts.uri.query(),
        ).unwrap_or_else(|| "/".to_string()),
        upstream_origin = %crate::api::handlers::shared::security_log_url_origin(&resolved.upstream_url),
        request_query = ?log_request_query,
        upstream_is_stream = resolved.upstream_is_stream,
        has_envelope = resolved.envelope_name.is_some(),
        "gateway built local openai responses decision payload"
    );
    let super::request::LocalOpenAiResponsesCandidatePayloadParts {
        auth_header,
        auth_value,
        mapped_model,
        provider_api_format,
        provider_request_body,
        provider_request_headers,
        upstream_url,
        execution_strategy,
        conversion_mode,
        is_antigravity: _,
        envelope_name: _,
        upstream_is_stream,
        transport,
        transport_profile: _,
        image_request_summary: _,
        request_redacted: _,
    } = resolved;
    let request_encoding = resolve_transport_request_encoding_policy(&transport);

    let mut decision = build_ai_execution_decision_response(AiExecutionDecisionResponseParts {
        decision_is_stream: spec_metadata.require_streaming,
        decision_kind: spec_metadata.decision_kind.to_string(),
        execution_strategy,
        conversion_mode,
        request_id: trace_id.to_string(),
        candidate_id: candidate_id.clone(),
        provider_name: transport.provider.name.clone(),
        provider_type: transport.provider.provider_type.clone(),
        provider_id: candidate.provider_id.clone(),
        endpoint_id: candidate.endpoint_id.clone(),
        key_id: candidate.key_id.clone(),
        upstream_base_url: transport.endpoint.base_url.clone(),
        upstream_url,
        provider_request_method: None,
        auth_header: Some(auth_header),
        auth_value: Some(auth_value),
        provider_api_format,
        client_api_format: spec_metadata.api_format.to_string(),
        model_name: input.requested_model.clone(),
        mapped_model,
        prompt_cache_key,
        provider_request_headers,
        provider_request_body: Some(provider_request_body),
        provider_request_body_base64: None,
        content_type: Some("application/json".to_string()),
        content_encoding: request_encoding.content_encoding,
        request_gzip: request_encoding.request_gzip,
        proxy,
        transport_profile,
        timeouts,
        upstream_is_stream,
        report_kind: spec_metadata.report_kind.map(ToOwned::to_owned),
        report_context: Some(report_context),
        auth_context: input.auth_context.clone(),
    });
    apply_provider_request_routing_policy_to_decision_with_websocket_mode(
        input,
        &mut decision,
        Some(transport.as_ref()),
        websocket_continuation,
    )?;
    Ok(Some(decision))
}
