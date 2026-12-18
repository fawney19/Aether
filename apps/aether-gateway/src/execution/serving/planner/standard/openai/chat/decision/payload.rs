use crate::execution::serving::build_request_trace_proxy_value;
use crate::execution::serving::planner::common::OPENAI_CHAT_STREAM_PLAN_KIND;
use crate::execution::serving::planner::decision_input::apply_provider_request_routing_policy_to_decision;
use crate::execution::serving::planner::report_context::{
    build_local_execution_report_context, insert_native_client_envelope_name,
    insert_provider_stream_event_api_format, mark_chat_pii_redaction,
    LocalExecutionReportContextParts,
};
use crate::execution::serving::planner::{
    build_ai_execution_decision_response, resolve_transport_request_encoding_policy,
    AiExecutionDecisionResponseParts,
};
use crate::execution::serving::transport::{
    resolve_transport_execution_timeouts, resolve_transport_profile,
};
use crate::observability::stage_metrics::observe_gateway_stage_ms;
use crate::{
    append_execution_contract_fields_to_value, append_local_failover_policy_to_value,
    AiExecutionDecision, AppState, GatewayError,
};

use super::request::{
    resolve_local_openai_chat_candidate_payload_parts, LocalOpenAiChatRequestPreparation,
};
use super::support::{LocalOpenAiChatCandidateAttempt, LocalOpenAiChatDecisionInput};

#[allow(clippy::too_many_arguments)]
pub(crate) async fn maybe_build_local_openai_chat_decision_payload_for_candidate(
    state: &AppState,
    parts: &http::request::Parts,
    trace_id: &str,
    body_json: &serde_json::Value,
    input: &LocalOpenAiChatDecisionInput,
    preparation: Option<&mut LocalOpenAiChatRequestPreparation>,
    attempt: LocalOpenAiChatCandidateAttempt,
    decision_kind: &str,
    report_kind: &str,
    upstream_is_stream: bool,
) -> Result<Option<AiExecutionDecision>, GatewayError> {
    let decision_is_stream = decision_kind == OPENAI_CHAT_STREAM_PLAN_KIND;
    let attempt_identity = attempt.attempt_identity();
    let LocalOpenAiChatCandidateAttempt {
        eligible,
        candidate_index,
        candidate_id,
        ..
    } = attempt;
    let upstream_is_stream = upstream_is_stream && eligible.candidate.supports_streaming;
    let payload_started_at = std::time::Instant::now();
    let Some(resolved) = resolve_local_openai_chat_candidate_payload_parts(
        state,
        parts,
        trace_id,
        body_json,
        input,
        preparation,
        &eligible,
        candidate_index,
        &candidate_id,
        decision_kind,
        report_kind,
        upstream_is_stream,
    )
    .await?
    else {
        observe_gateway_stage_ms(
            "stream_candidate_payload_parts",
            payload_started_at.elapsed().as_millis() as u64,
        );
        return Ok(None);
    };
    observe_gateway_stage_ms(
        "stream_candidate_payload_parts",
        payload_started_at.elapsed().as_millis() as u64,
    );
    let candidate = &eligible.candidate;
    let upstream_is_stream =
        crate::execution::serving::planner::common::resolve_upstream_is_stream_for_provider(
            resolved.transport.endpoint.config.as_ref(),
            resolved.transport.provider.provider_type.as_str(),
            resolved.provider_api_format.as_str(),
            upstream_is_stream,
            false,
        );

    let prompt_cache_key = resolved
        .provider_request_body
        .get("prompt_cache_key")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    let proxy_started_at = std::time::Instant::now();
    let proxy = state
        .resolve_transport_proxy_snapshot_with_tunnel_affinity(&resolved.transport)
        .await;
    observe_gateway_stage_ms(
        "stream_candidate_proxy",
        proxy_started_at.elapsed().as_millis() as u64,
    );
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
        extra_fields.insert(
            "envelope_name".to_string(),
            serde_json::Value::String(envelope_name.to_string()),
        );
        insert_native_client_envelope_name(&mut extra_fields, envelope_name, parts.uri.path());
    }
    insert_provider_stream_event_api_format(
        &mut extra_fields,
        resolved.transport.provider.provider_type.as_str(),
    );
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
        extra_fields.insert("chatgpt_web_image".to_string(), serde_json::json!(true));
    }
    let super::request::LocalOpenAiChatCandidatePayloadParts {
        client_api_format,
        auth_header,
        auth_value,
        mapped_model,
        provider_api_format,
        provider_request_body,
        provider_request_headers,
        upstream_url,
        execution_strategy,
        conversion_mode,
        report_kind,
        envelope_name,
        transport,
        request_redacted,
        transport_profile: _,
        image_request_summary: _,
    } = resolved;
    let original_request_body_json = if request_redacted {
        Some(&provider_request_body)
    } else {
        Some(body_json)
    };
    let effective_headers = input.effective_headers(&parts.headers);
    mark_chat_pii_redaction(&mut extra_fields, parts, request_redacted);
    let report_context_started_at = std::time::Instant::now();
    let report_context = append_local_failover_policy_to_value(
        append_execution_contract_fields_to_value(
            build_local_execution_report_context(LocalExecutionReportContextParts {
                auth_context: &input.auth_context,
                request_id: trace_id,
                candidate_id: &candidate_id,
                attempt_identity,
                model: &input.requested_model,
                provider_name: &transport.provider.name,
                provider_id: &candidate.provider_id,
                endpoint_id: &candidate.endpoint_id,
                key_id: &candidate.key_id,
                key_name: Some(&candidate.key_name),
                model_id: Some(&candidate.model_id),
                global_model_id: Some(&candidate.global_model_id),
                global_model_name: Some(&candidate.global_model_name),
                provider_api_format: &provider_api_format,
                client_api_format: &client_api_format,
                mapped_model: Some(&mapped_model),
                candidate_group_id: eligible.orchestration.candidate_group_id.as_deref(),
                pool_key_lease: eligible.orchestration.pool_key_lease.as_ref(),
                ranking: eligible.ranking.as_ref(),
                upstream_url: Some(&upstream_url),
                header_rules: transport.endpoint.header_rules.as_ref(),
                body_rules: transport.endpoint.body_rules.as_ref(),
                provider_request_method: Some(serde_json::Value::Null),
                provider_request_headers: Some(&provider_request_headers),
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
                upstream_is_stream,
                has_envelope: envelope_name.is_some(),
                needs_conversion: matches!(
                    conversion_mode,
                    crate::execution::serving::ConversionMode::Bidirectional
                ),
                extra_fields,
            }),
            execution_strategy,
            conversion_mode,
            client_api_format.as_str(),
            candidate.endpoint_api_format.as_str(),
        ),
        &transport,
    );
    observe_gateway_stage_ms(
        "stream_candidate_report_context",
        report_context_started_at.elapsed().as_millis() as u64,
    );
    let request_encoding = resolve_transport_request_encoding_policy(&transport);

    let decision_started_at = std::time::Instant::now();
    let mut decision = build_ai_execution_decision_response(AiExecutionDecisionResponseParts {
        decision_is_stream,
        decision_kind: decision_kind.to_string(),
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
        client_api_format: "openai:chat".to_string(),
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
        report_kind: Some(report_kind),
        report_context: Some(report_context),
        auth_context: input.auth_context.clone(),
    });
    apply_provider_request_routing_policy_to_decision(
        input,
        &mut decision,
        Some(transport.as_ref()),
    )?;
    observe_gateway_stage_ms(
        "stream_candidate_decision_build",
        decision_started_at.elapsed().as_millis() as u64,
    );
    Ok(Some(decision))
}
