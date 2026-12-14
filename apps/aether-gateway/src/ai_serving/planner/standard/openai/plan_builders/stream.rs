use std::collections::BTreeMap;

use aether_contracts::RequestBody;

use super::super::{
    augment_sync_report_context, build_ai_execution_plan_from_decision,
    generic_decision_missing_exact_provider_request, take_ai_decision_plan_core,
    take_ai_upstream_auth_pair, take_non_empty_string, AiExecutionPlanFromDecisionParts,
    AiStreamAttempt,
};
use crate::ai_serving::planner::common::enforce_provider_body_stream_policy;
use crate::ai_serving::provider_adaptation_requires_eventstream_accept;
use crate::ai_serving::transport::{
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
        .and_then(crate::ai_serving::api::sanitize_request_query_string);
    tracing::debug!(
        event_name = "local_openai_responses_stream_plan_built",
        log_type = "debug",
        request_id = %plan.request_id,
        candidate_id = ?plan.candidate_id,
        provider_id = %plan.provider_id,
        endpoint_id = %plan.endpoint_id,
        key_id = %plan.key_id,
        downstream_path_and_query = %crate::ai_serving::pure::sanitize_request_path_and_query(
            parts.uri.path(),
            parts.uri.query(),
        ).unwrap_or_else(|| "/".to_string()),
        upstream_origin = %crate::handlers::shared::security_log_url_origin(&plan.url),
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
mod tests {
    use std::collections::BTreeMap;

    use serde_json::{json, Value};

    use super::{
        build_openai_chat_stream_plan_from_decision,
        build_openai_responses_stream_plan_from_decision,
    };
    use crate::AiExecutionDecision;

    fn object_keys(value: &Value) -> Vec<&str> {
        value
            .as_object()
            .expect("value should be an object")
            .keys()
            .map(String::as_str)
            .collect()
    }

    fn sample_responses_payload() -> AiExecutionDecision {
        AiExecutionDecision {
            target: Default::default(),
            action: "stream".to_string(),
            decision_kind: Some("openai_responses_stream".to_string()),
            execution_strategy: None,
            conversion_mode: None,
            request_id: Some("req_123".to_string()),
            candidate_id: Some("cand_123".to_string()),
            provider_name: Some("Codex".to_string()),
            provider_type: Some("codex".to_string()),
            provider_id: Some("prov_123".to_string()),
            endpoint_id: Some("ep_123".to_string()),
            key_id: Some("key_123".to_string()),
            upstream_base_url: Some("https://example.com".to_string()),
            upstream_url: Some("https://example.com/v1/responses".to_string()),
            provider_request_method: None,
            auth_header: Some("authorization".to_string()),
            auth_value: Some("Bearer test".to_string()),
            provider_api_format: Some("openai:responses".to_string()),
            client_api_format: Some("openai:responses".to_string()),
            provider_contract: Some("openai:responses".to_string()),
            client_contract: Some("openai:responses".to_string()),
            model_name: Some("gpt-5.4".to_string()),
            mapped_model: Some("gpt-5.4".to_string()),
            prompt_cache_key: Some("cache-key".to_string()),
            extra_headers: BTreeMap::new(),
            provider_request_headers: BTreeMap::from([(
                "content-type".to_string(),
                "application/json".to_string(),
            )]),
            provider_request_body: Some(json!({
                "text": {"verbosity": "low"},
                "input": [],
                "model": "gpt-5.4",
                "store": false,
                "tools": [],
                "stream": true,
                "include": ["reasoning.encrypted_content"],
                "reasoning": {"effort": "high"},
                "tool_choice": "auto",
                "instructions": "You are Codex.",
                "prompt_cache_key": "cache-key"
            })),
            provider_request_body_base64: None,
            content_type: Some("application/json".to_string()),
            content_encoding: None,
            request_gzip: None,
            proxy: None,
            transport_profile: None,
            timeouts: None,
            upstream_is_stream: true,
            report_kind: Some("openai_responses_stream_success".to_string()),
            report_context: Some(json!({})),
            auth_context: None,
        }
    }

    #[test]
    fn build_openai_responses_stream_plan_preserves_provider_request_body_order_in_plan_and_report()
    {
        let parts = http::Request::builder()
            .uri("http://localhost/v1/responses")
            .body(())
            .expect("request should build")
            .into_parts()
            .0;
        let payload = sample_responses_payload();

        let built =
            build_openai_responses_stream_plan_from_decision(&parts, &json!({}), payload, false)
                .expect("plan build should succeed")
                .expect("plan should be produced");
        let plan_body = built
            .plan
            .body
            .json_body
            .as_ref()
            .expect("plan json body should exist");
        assert_eq!(
            object_keys(plan_body),
            vec![
                "text",
                "input",
                "model",
                "store",
                "tools",
                "stream",
                "include",
                "reasoning",
                "tool_choice",
                "instructions",
                "prompt_cache_key",
            ]
        );
        assert!(
            built
                .report_context
                .as_ref()
                .and_then(|value| value.get("provider_request_body"))
                .is_none(),
            "report context should not duplicate provider request body"
        );
    }

    #[test]
    fn build_compact_stream_plan_preserves_non_stream_upstream_mode() {
        let parts = http::Request::builder()
            .uri("http://localhost/v1/responses/compact")
            .body(())
            .expect("request should build")
            .into_parts()
            .0;
        let mut payload = sample_responses_payload();
        payload.decision_kind = Some("openai_responses_compact_stream".to_string());
        payload.upstream_url = Some("https://example.com/v1/responses/compact".to_string());
        payload.provider_api_format = Some("openai:responses:compact".to_string());
        payload.client_api_format = Some("openai:responses:compact".to_string());
        payload.upstream_is_stream = false;
        payload.provider_request_body = Some(json!({
            "model": "gpt-5.6-sol",
            "input": [],
            "instructions": "You are Codex.",
            "tools": [],
            "parallel_tool_calls": true,
            "reasoning": {"effort": "high"},
            "prompt_cache_key": "cache-key",
            "text": {"verbosity": "low"}
        }));

        let built =
            build_openai_responses_stream_plan_from_decision(&parts, &json!({}), payload, true)
                .expect("plan build should succeed")
                .expect("plan should be produced");

        assert!(!built.plan.stream);
        assert!(built
            .plan
            .body
            .json_body
            .as_ref()
            .is_some_and(|body| body.get("stream").is_none()));
        assert!(!built.plan.headers.contains_key("accept"));
    }

    #[test]
    fn build_openai_chat_stream_plan_fallback_preserves_complete_same_format_headers() {
        let parts = http::Request::builder()
            .uri("http://localhost/v1/chat/completions")
            .header(http::header::AUTHORIZATION, "Bearer client-token")
            .header("x-stainless-runtime-version", "v24.0.0")
            .header("x-app", "codex")
            .body(())
            .expect("request should build")
            .into_parts()
            .0;
        let payload = AiExecutionDecision {
            target: Default::default(),
            action: "stream".to_string(),
            decision_kind: Some("openai_chat_stream".to_string()),
            execution_strategy: None,
            conversion_mode: None,
            request_id: Some("req_stream_456".to_string()),
            candidate_id: Some("cand_stream_456".to_string()),
            provider_name: Some("OpenAI".to_string()),
            provider_type: Some("openai".to_string()),
            provider_id: Some("prov_stream_456".to_string()),
            endpoint_id: Some("ep_stream_456".to_string()),
            key_id: Some("key_stream_456".to_string()),
            upstream_base_url: Some("https://example.com".to_string()),
            upstream_url: Some("https://example.com/v1/chat/completions".to_string()),
            provider_request_method: None,
            auth_header: Some("authorization".to_string()),
            auth_value: Some("Bearer upstream-token".to_string()),
            provider_api_format: Some("openai:chat".to_string()),
            client_api_format: Some("openai:chat".to_string()),
            provider_contract: Some("openai:chat".to_string()),
            client_contract: Some("openai:chat".to_string()),
            model_name: Some("gpt-5.4".to_string()),
            mapped_model: Some("gpt-5.4".to_string()),
            prompt_cache_key: None,
            extra_headers: BTreeMap::new(),
            provider_request_headers: BTreeMap::new(),
            provider_request_body: Some(json!({"model":"gpt-5.4","messages":[],"stream":true})),
            provider_request_body_base64: None,
            content_type: Some("application/json".to_string()),
            content_encoding: None,
            request_gzip: None,
            proxy: None,
            transport_profile: None,
            timeouts: None,
            upstream_is_stream: true,
            report_kind: Some("openai_chat_stream_success".to_string()),
            report_context: Some(json!({})),
            auth_context: None,
        };

        let built = build_openai_chat_stream_plan_from_decision(&parts, &json!({}), payload)
            .expect("plan build should succeed")
            .expect("plan should be produced");

        assert_eq!(
            built.plan.headers.get("authorization").map(String::as_str),
            Some("Bearer upstream-token")
        );
        assert_eq!(
            built
                .plan
                .headers
                .get("x-stainless-runtime-version")
                .map(String::as_str),
            Some("v24.0.0")
        );
        assert_eq!(
            built.plan.headers.get("x-app").map(String::as_str),
            Some("codex")
        );
        assert_eq!(
            built.plan.headers.get("accept").map(String::as_str),
            Some("text/event-stream")
        );
    }

    #[test]
    fn build_openai_chat_stream_plan_preserves_force_non_stream_upstream_mode() {
        fn force_non_stream_payload(provider_request_body: Option<Value>) -> AiExecutionDecision {
            AiExecutionDecision {
                target: Default::default(),
                action: "stream".to_string(),
                decision_kind: Some("openai_chat_stream".to_string()),
                execution_strategy: None,
                conversion_mode: None,
                request_id: Some("req_force_non_stream".to_string()),
                candidate_id: Some("cand_force_non_stream".to_string()),
                provider_name: Some("OpenAI".to_string()),
                provider_type: Some("openai".to_string()),
                provider_id: Some("prov_force_non_stream".to_string()),
                endpoint_id: Some("ep_force_non_stream".to_string()),
                key_id: Some("key_force_non_stream".to_string()),
                upstream_base_url: Some("https://example.com".to_string()),
                upstream_url: Some("https://example.com/v1/chat/completions".to_string()),
                provider_request_method: None,
                auth_header: Some("authorization".to_string()),
                auth_value: Some("Bearer upstream-token".to_string()),
                provider_api_format: Some("openai:chat".to_string()),
                client_api_format: Some("openai:chat".to_string()),
                provider_contract: Some("openai:chat".to_string()),
                client_contract: Some("openai:chat".to_string()),
                model_name: Some("gpt-5.4".to_string()),
                mapped_model: Some("gpt-5.4".to_string()),
                prompt_cache_key: None,
                extra_headers: BTreeMap::new(),
                provider_request_headers: BTreeMap::new(),
                provider_request_body,
                provider_request_body_base64: None,
                content_type: Some("application/json".to_string()),
                content_encoding: None,
                request_gzip: None,
                proxy: None,
                transport_profile: None,
                timeouts: None,
                upstream_is_stream: false,
                report_kind: Some("openai_chat_stream_success".to_string()),
                report_context: Some(json!({})),
                auth_context: None,
            }
        }

        let parts = http::Request::builder()
            .uri("http://localhost/v1/chat/completions")
            .body(())
            .expect("request should build")
            .into_parts()
            .0;

        let built = build_openai_chat_stream_plan_from_decision(
            &parts,
            &json!({}),
            force_non_stream_payload(Some(json!({
                "model": "gpt-5.4",
                "messages": [],
                "stream": false
            }))),
        )
        .expect("plan build should succeed")
        .expect("plan should be produced");

        assert!(!built.plan.stream);
        assert_eq!(
            built
                .plan
                .body
                .json_body
                .as_ref()
                .and_then(|body| body.get("stream"))
                .and_then(Value::as_bool),
            Some(false)
        );

        let fallback_body = json!({
            "model": "client-model",
            "messages": [],
            "stream": true
        });
        let built = build_openai_chat_stream_plan_from_decision(
            &parts,
            &fallback_body,
            force_non_stream_payload(None),
        )
        .expect("fallback plan build should succeed")
        .expect("fallback plan should be produced");

        assert!(!built.plan.stream);
        assert_eq!(
            built
                .plan
                .body
                .json_body
                .as_ref()
                .and_then(|body| body.get("stream"))
                .and_then(Value::as_bool),
            Some(false)
        );
    }

    #[test]
    fn build_openai_chat_stream_plan_fallback_restores_claude_headers_for_cross_format() {
        let parts = http::Request::builder()
            .uri("http://localhost/v1/chat/completions")
            .header("anthropic-beta", "prompt-caching-2024-07-31")
            .header("x-stainless-runtime-version", "v24.0.0")
            .body(())
            .expect("request should build")
            .into_parts()
            .0;
        let payload = AiExecutionDecision {
            target: Default::default(),
            action: "stream".to_string(),
            decision_kind: Some("openai_chat_stream".to_string()),
            execution_strategy: None,
            conversion_mode: Some("format_conversion".to_string()),
            request_id: Some("req_stream_789".to_string()),
            candidate_id: Some("cand_stream_789".to_string()),
            provider_name: Some("Claude".to_string()),
            provider_type: Some("anthropic".to_string()),
            provider_id: Some("prov_stream_789".to_string()),
            endpoint_id: Some("ep_stream_789".to_string()),
            key_id: Some("key_stream_789".to_string()),
            upstream_base_url: Some("https://example.com".to_string()),
            upstream_url: Some("https://example.com/v1/messages".to_string()),
            provider_request_method: None,
            auth_header: Some("x-api-key".to_string()),
            auth_value: Some("sk-upstream-claude".to_string()),
            provider_api_format: Some("claude:messages".to_string()),
            client_api_format: Some("openai:chat".to_string()),
            provider_contract: Some("claude:messages".to_string()),
            client_contract: Some("openai:chat".to_string()),
            model_name: Some("claude-sonnet-4-5".to_string()),
            mapped_model: Some("claude-sonnet-4-5".to_string()),
            prompt_cache_key: None,
            extra_headers: BTreeMap::new(),
            provider_request_headers: BTreeMap::new(),
            provider_request_body: Some(
                json!({"model":"claude-sonnet-4-5","messages":[],"stream":true}),
            ),
            provider_request_body_base64: None,
            content_type: Some("application/json".to_string()),
            content_encoding: None,
            request_gzip: None,
            proxy: None,
            transport_profile: None,
            timeouts: None,
            upstream_is_stream: true,
            report_kind: Some("openai_chat_stream_success".to_string()),
            report_context: Some(json!({})),
            auth_context: None,
        };

        let built = build_openai_chat_stream_plan_from_decision(&parts, &json!({}), payload)
            .expect("plan build should succeed")
            .expect("plan should be produced");

        assert_eq!(
            built.plan.headers.get("x-api-key").map(String::as_str),
            Some("sk-upstream-claude")
        );
        assert_eq!(
            built.plan.headers.get("anthropic-beta").map(String::as_str),
            Some("prompt-caching-2024-07-31")
        );
        assert_eq!(
            built
                .plan
                .headers
                .get("anthropic-version")
                .map(String::as_str),
            Some("2023-06-01")
        );
        assert_eq!(
            built.plan.headers.get("accept").map(String::as_str),
            Some("text/event-stream")
        );
    }
}
