use crate::execution::serving::build_request_trace_proxy_value;
use crate::execution::serving::planner::decision_input::apply_provider_request_routing_policy_to_decision;
use crate::execution::serving::planner::report_context::{
    build_local_execution_report_context, LocalExecutionReportContextParts,
};
use crate::execution::serving::planner::spec_metadata::local_openai_image_spec_metadata;
use crate::execution::serving::planner::{
    build_ai_execution_decision_response, resolve_transport_request_encoding_policy,
    AiExecutionDecisionResponseParts,
};
use crate::execution::serving::transport::{
    resolve_transport_execution_timeouts, resolve_transport_profile,
};
use crate::execution::serving::{ai_local_execution_contract_for_formats, PlannerAppState};
use crate::{
    append_execution_contract_fields_to_value, append_local_failover_policy_to_value,
    AiExecutionDecision, AppState, GatewayError,
};

use super::request::resolve_local_openai_image_candidate_payload_parts;
use super::support::{LocalOpenAiImageCandidateAttempt, LocalOpenAiImageDecisionInput};
use super::LocalOpenAiImageSpec;

pub(super) async fn maybe_build_local_openai_image_decision_payload_for_candidate(
    state: &AppState,
    parts: &http::request::Parts,
    body_json: &serde_json::Value,
    body_base64: Option<&str>,
    trace_id: &str,
    input: &LocalOpenAiImageDecisionInput,
    attempt: LocalOpenAiImageCandidateAttempt,
    spec: LocalOpenAiImageSpec,
) -> Result<Option<AiExecutionDecision>, GatewayError> {
    let spec_metadata = local_openai_image_spec_metadata(spec);
    let planner_state = PlannerAppState::new(state);
    let attempt_identity = attempt.attempt_identity();
    let Some(resolved) = resolve_local_openai_image_candidate_payload_parts(
        state,
        parts,
        body_json,
        body_base64,
        trace_id,
        input,
        &attempt,
        spec,
    )
    .await
    else {
        return Ok(None);
    };
    let LocalOpenAiImageCandidateAttempt {
        eligible,
        candidate_id,
        ..
    } = attempt;
    let candidate = eligible.candidate;
    let transport = resolved.transport;
    let provider_api_format = resolved.provider_api_format.clone();
    let needs_conversion = provider_api_format != spec_metadata.api_format;
    let (execution_strategy, conversion_mode) = ai_local_execution_contract_for_formats(
        spec_metadata.api_format,
        provider_api_format.as_str(),
    );
    let proxy = planner_state
        .app()
        .resolve_transport_proxy_snapshot_with_tunnel_affinity(&transport)
        .await;
    let transport_profile = resolved
        .transport_profile
        .clone()
        .or_else(|| resolve_transport_profile(&transport));
    let mut extra_fields = serde_json::Map::new();
    if let Some(proxy_value) = build_request_trace_proxy_value(Some(&transport), proxy.as_ref()) {
        extra_fields.insert("proxy".to_string(), proxy_value);
    }
    extra_fields.insert("image_request".to_string(), resolved.input_summary.clone());
    if transport
        .provider
        .provider_type
        .trim()
        .eq_ignore_ascii_case("chatgpt_web")
    {
        extra_fields.insert(
            "chatgpt_web_image".to_string(),
            serde_json::Value::Bool(true),
        );
    }
    let upstream_is_stream = resolved.upstream_is_stream;
    let effective_headers = input.effective_headers(&parts.headers);
    let report_context = append_execution_contract_fields_to_value(
        build_local_execution_report_context(LocalExecutionReportContextParts {
            auth_context: &input.auth_context,
            request_id: trace_id,
            candidate_id: &candidate_id,
            attempt_identity,
            model: &resolved.requested_model,
            provider_name: &transport.provider.name,
            provider_id: &candidate.provider_id,
            endpoint_id: &candidate.endpoint_id,
            key_id: &candidate.key_id,
            key_name: None,
            model_id: Some(&candidate.model_id),
            global_model_id: Some(&candidate.global_model_id),
            global_model_name: Some(&candidate.global_model_name),
            provider_api_format: provider_api_format.as_str(),
            client_api_format: spec_metadata.api_format,
            mapped_model: Some(&resolved.mapped_model),
            candidate_group_id: eligible.orchestration.candidate_group_id.as_deref(),
            pool_key_lease: eligible.orchestration.pool_key_lease.as_ref(),
            ranking: eligible.ranking.as_ref(),
            upstream_url: Some(&resolved.upstream_url),
            header_rules: transport.endpoint.header_rules.as_ref(),
            body_rules: transport.endpoint.body_rules.as_ref(),
            provider_request_method: Some(serde_json::Value::String(parts.method.to_string())),
            provider_request_headers: Some(&resolved.provider_request_headers),
            original_headers: effective_headers,
            request_path: Some(parts.uri.path()),
            request_query_string: parts.uri.query(),
            request_origin: Some(crate::execution::serving::request_origin_from_parts(parts)),
            original_request_body_json: Some(body_json),
            original_request_body_base64: body_base64,
            client_session_affinity: input.client_session_affinity.as_ref(),
            routing_policy: input.routing_policy.as_ref(),
            scheduler_affinity_epoch: eligible.orchestration.scheduler_affinity_epoch,
            sticky_key_attempts: eligible.orchestration.sticky_key_attempts,
            client_requested_stream: spec_metadata.require_streaming,
            upstream_is_stream,
            has_envelope: false,
            needs_conversion,
            extra_fields,
        }),
        execution_strategy,
        conversion_mode,
        spec_metadata.api_format,
        provider_api_format.as_str(),
    );
    let report_context = append_local_failover_policy_to_value(report_context, &transport);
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
        upstream_url: resolved.upstream_url,
        provider_request_method: Some(parts.method.to_string()),
        auth_header: Some(resolved.auth_header),
        auth_value: Some(resolved.auth_value),
        provider_api_format,
        client_api_format: spec_metadata.api_format.to_string(),
        model_name: resolved.requested_model,
        mapped_model: resolved.mapped_model,
        prompt_cache_key: None,
        provider_request_headers: resolved.provider_request_headers,
        provider_request_body: Some(resolved.provider_request_body),
        provider_request_body_base64: None,
        content_type: Some("application/json".to_string()),
        content_encoding: request_encoding.content_encoding,
        request_gzip: request_encoding.request_gzip,
        proxy,
        transport_profile,
        timeouts: resolve_transport_execution_timeouts(&transport),
        upstream_is_stream,
        report_kind: spec_metadata.report_kind.map(ToOwned::to_owned),
        report_context: Some(report_context),
        auth_context: input.auth_context.clone(),
    });
    apply_provider_request_routing_policy_to_decision(
        input,
        &mut decision,
        Some(transport.as_ref()),
    )?;
    Ok(Some(decision))
}
