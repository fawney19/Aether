use std::collections::BTreeMap;

use aether_contracts::RequestBody;

use super::super::{
    augment_sync_report_context, build_ai_execution_plan_from_decision,
    generic_decision_missing_exact_provider_request, take_ai_decision_plan_core,
    take_ai_upstream_auth_pair, take_non_empty_string, AiExecutionPlanFromDecisionParts,
    AiStreamAttempt,
};
use crate::execution::serving::planner::common::enforce_provider_body_stream_policy;
use crate::execution::serving::provider_adaptation_requires_eventstream_accept;
use crate::execution::serving::transport::{
    build_standard_plan_fallback_headers, build_standard_plan_fallback_openai_chat_url,
    build_standard_plan_fallback_openai_responses_url, StandardPlanFallbackAcceptPolicy,
    StandardPlanFallbackHeadersInput,
};
use crate::{AiExecutionDecision, GatewayError};

fn effective_stream_accept_mode(
    payload_upstream_is_stream: bool,
    provider_request_body: &serde_json::Value,
) -> bool {
    payload_upstream_is_stream
        || provider_request_body
            .as_object()
            .and_then(|body| body.get("stream"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
}

pub(crate) fn build_openai_chat_stream_plan_from_decision(
    parts: &http::request::Parts,
    body_json: &serde_json::Value,
    payload: AiExecutionDecision,
) -> Result<Option<AiStreamAttempt>, GatewayError> {
    let mut payload = payload;
    let Some(core) = take_ai_decision_plan_core(&mut payload) else {
        return Ok(None);
    };
    let Some(auth_pair) = take_ai_upstream_auth_pair(&mut payload) else {
        return Ok(None);
    };
    let url = if let Some(upstream_url) = take_non_empty_string(&mut payload.upstream_url) {
        upstream_url
    } else {
        let Some(upstream_base_url) = take_non_empty_string(&mut payload.upstream_base_url) else {
            return Ok(None);
        };
        build_standard_plan_fallback_openai_chat_url(&upstream_base_url, parts.uri.query())
    };
    let provider_request_body_value = if let Some(body) = payload.provider_request_body.take() {
        body
    } else {
        let Some(request_body_object) = body_json.as_object() else {
            return Ok(None);
        };

        let mut provider_request_body = serde_json::Map::from_iter(
            request_body_object
                .iter()
                .map(|(key, value)| (key.clone(), value.clone())),
        );
        if let Some(mapped_model) = take_non_empty_string(&mut payload.mapped_model) {
            provider_request_body
                .insert("model".to_string(), serde_json::Value::String(mapped_model));
        }
        let require_body_stream_field = provider_request_body.contains_key("stream");
        let mut provider_request_body = serde_json::Value::Object(provider_request_body);
        enforce_provider_body_stream_policy(
            &mut provider_request_body,
            core.provider_api_format.as_str(),
            payload.upstream_is_stream,
            require_body_stream_field,
        );
        let Some(provider_request_object) = provider_request_body.as_object_mut() else {
            return Ok(None);
        };
        if let Some(prompt_cache_key) = take_non_empty_string(&mut payload.prompt_cache_key) {
            let existing = provider_request_object
                .get("prompt_cache_key")
                .and_then(|value| value.as_str())
                .map(str::trim)
                .unwrap_or_default();
            if existing.is_empty() {
                provider_request_object.insert(
                    "prompt_cache_key".to_string(),
                    serde_json::Value::String(prompt_cache_key),
                );
            }
        }
        provider_request_body
    };
    let effective_upstream_is_stream =
        effective_stream_accept_mode(payload.upstream_is_stream, &provider_request_body_value);
    let extra_headers = std::mem::take(&mut payload.extra_headers);
    let mut provider_request_headers =
        build_standard_plan_fallback_headers(StandardPlanFallbackHeadersInput {
            request_headers: &parts.headers,
            existing_provider_request_headers: std::mem::take(
                &mut payload.provider_request_headers,
            ),
            auth_header: auth_pair.as_ref().map(|pair| pair.header.as_str()),
            auth_value: auth_pair.as_ref().map(|pair| pair.value.as_str()),
            extra_headers: &extra_headers,
            content_type: payload.content_type.as_deref(),
            provider_api_format: core.provider_api_format.as_str(),
            client_api_format: core.client_api_format.as_str(),
            upstream_is_stream: effective_upstream_is_stream,
            build_from_request_when_empty: true,
            accept_policy: StandardPlanFallbackAcceptPolicy::TextEventStreamIfStreamingOrWildcard,
        });
    let content_type = payload
        .content_type
        .take()
        .or_else(|| Some("application/json".to_string()));
    let report_context = augment_sync_report_context(
        payload.report_context.take(),
        &provider_request_headers,
        &provider_request_body_value,
    )?;
    let plan = build_ai_execution_plan_from_decision(
        &mut payload,
        AiExecutionPlanFromDecisionParts {
            core,
            method: "POST".to_string(),
            url,
            headers: std::mem::take(&mut provider_request_headers),
            content_type,
            body: RequestBody::from_json(provider_request_body_value),
            stream: effective_upstream_is_stream,
        },
    )?;

    Ok(Some(AiStreamAttempt {
        plan,
        report_kind: payload.report_kind,
        report_context,
    }))
}

pub(crate) fn build_openai_responses_stream_plan_from_decision(
    parts: &http::request::Parts,
    _body_json: &serde_json::Value,
    payload: AiExecutionDecision,
    compact: bool,
) -> Result<Option<AiStreamAttempt>, GatewayError> {
    let mut payload = payload;
    if generic_decision_missing_exact_provider_request(&payload) {
        return Ok(None);
    }
    let Some(core) = take_ai_decision_plan_core(&mut payload) else {
        return Ok(None);
    };
    let Some(auth_pair) = take_ai_upstream_auth_pair(&mut payload) else {
        return Ok(None);
    };
    let url = if let Some(upstream_url) = take_non_empty_string(&mut payload.upstream_url) {
        upstream_url
    } else {
        let Some(upstream_base_url) = take_non_empty_string(&mut payload.upstream_base_url) else {
            return Ok(None);
        };
        build_standard_plan_fallback_openai_responses_url(
            &upstream_base_url,
            parts.uri.query(),
            compact,
        )
    };
    let Some(provider_request_body_value) = payload.provider_request_body.take() else {
        return Ok(None);
    };

    let envelope_name = payload
        .report_context
        .as_ref()
        .and_then(|context| context.get("envelope_name"))
        .and_then(serde_json::Value::as_str);
    let effective_upstream_is_stream =
        effective_stream_accept_mode(payload.upstream_is_stream, &provider_request_body_value);
    let accept_policy = if effective_upstream_is_stream
        && provider_adaptation_requires_eventstream_accept(
            envelope_name,
            core.provider_api_format.as_str(),
        ) {
        StandardPlanFallbackAcceptPolicy::ProviderEventStreamIfMissing
    } else if envelope_name.is_some() {
        StandardPlanFallbackAcceptPolicy::TextEventStreamIfStreaming
    } else {
        StandardPlanFallbackAcceptPolicy::TextEventStreamIfStreamingOrWildcard
    };
    let mut provider_request_headers =
        build_standard_plan_fallback_headers(StandardPlanFallbackHeadersInput {
            request_headers: &parts.headers,
            existing_provider_request_headers: std::mem::take(
                &mut payload.provider_request_headers,
            ),
            auth_header: auth_pair.as_ref().map(|pair| pair.header.as_str()),
            auth_value: auth_pair.as_ref().map(|pair| pair.value.as_str()),
            extra_headers: &BTreeMap::new(),
            content_type: payload.content_type.as_deref(),
            provider_api_format: core.provider_api_format.as_str(),
            client_api_format: core.client_api_format.as_str(),
            upstream_is_stream: effective_upstream_is_stream,
            build_from_request_when_empty: false,
            accept_policy,
        });
    let content_type = payload
        .content_type
        .take()
        .or_else(|| Some("application/json".to_string()));
    let report_context = augment_sync_report_context(
        payload.report_context.take(),
        &provider_request_headers,
        &provider_request_body_value,
    )?;
    let plan = build_ai_execution_plan_from_decision(
        &mut payload,
        AiExecutionPlanFromDecisionParts {
            core,
            method: "POST".to_string(),
            url,
            headers: std::mem::take(&mut provider_request_headers),
            content_type,
            body: RequestBody::from_json(provider_request_body_value),
            stream: effective_upstream_is_stream,
        },
    )?;

    let log_downstream_query = parts
        .uri
        .query()
        .and_then(crate::execution::serving::api::sanitize_request_query_string);
    tracing::debug!(
        event_name = "local_openai_responses_stream_plan_built",
        log_type = "debug",
        request_id = %plan.request_id,
        candidate_id = ?plan.candidate_id,
        provider_id = %plan.provider_id,
        endpoint_id = %plan.endpoint_id,
        key_id = %plan.key_id,
        downstream_path_and_query = %crate::execution::serving::pure::sanitize_request_path_and_query(
            parts.uri.path(),
            parts.uri.query(),
        ).unwrap_or_else(|| "/".to_string()),
        upstream_origin = %crate::api::handlers::shared::security_log_url_origin(&plan.url),
        downstream_path = %parts.uri.path(),
        downstream_query = ?log_downstream_query,
        client_api_format = %plan.client_api_format,
        provider_api_format = %plan.provider_api_format,
        upstream_is_stream = effective_upstream_is_stream,
        compact,
        "gateway built local openai responses stream execution plan"
    );

    Ok(Some(AiStreamAttempt {
        plan,
        report_kind: payload.report_kind,
        report_context,
    }))
}

#[cfg(test)]
mod tests;
