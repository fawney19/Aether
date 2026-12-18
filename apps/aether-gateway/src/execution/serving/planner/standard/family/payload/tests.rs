use std::sync::Arc;

use aether_provider_transport::snapshot::{
    GatewayProviderTransportEndpoint, GatewayProviderTransportKey,
    GatewayProviderTransportProvider, GatewayProviderTransportSnapshot,
};
use aether_scheduling_selection::SchedulerMinimalCandidateSelectionCandidate;
use serde_json::json;

use super::maybe_build_local_standard_decision_payload_for_candidate;
use crate::execution::orchestration::LocalExecutionCandidateMetadata;
use crate::execution::serving::planner::candidate_materialization::LocalExecutionCandidateAttempt;
use crate::execution::serving::planner::candidate_resolution::{
    EligibleLocalExecutionCandidate, LocalExecutionCandidateKind,
};
use crate::execution::serving::planner::decision_input::LocalRequestedModelDecisionInput;
use crate::execution::serving::{
    ExecutionRuntimeAuthContext, GatewayAuthApiKeySnapshot, LocalStandardSourceFamily,
    LocalStandardSourceMode, LocalStandardSpec,
};

fn sample_auth_snapshot() -> GatewayAuthApiKeySnapshot {
    GatewayAuthApiKeySnapshot {
        user_id: "user-1".to_string(),
        username: "alice".to_string(),
        email: None,
        user_role: "user".to_string(),
        user_auth_source: "local".to_string(),
        user_is_active: true,
        user_is_deleted: false,
        user_rate_limit: None,
        user_allowed_providers: None,
        user_allowed_api_formats: None,
        user_allowed_models: None,
        api_key_id: "api-key-1".to_string(),
        api_key_name: Some("default".to_string()),
        api_key_is_active: true,
        api_key_is_locked: false,
        api_key_is_standalone: false,
        api_key_rate_limit: None,
        api_key_concurrent_limit: None,
        api_key_expires_at_unix_secs: None,
        api_key_allowed_providers: None,
        api_key_allowed_api_formats: None,
        api_key_allowed_models: None,
        api_key_ip_rules: None,
        currently_usable: true,
    }
}

fn sample_input() -> LocalRequestedModelDecisionInput {
    LocalRequestedModelDecisionInput {
        auth_context: ExecutionRuntimeAuthContext {
            user_id: "user-1".to_string(),
            api_key_id: "api-key-1".to_string(),
            username: Some("alice".to_string()),
            api_key_name: Some("default".to_string()),
            balance_remaining: Some(10.0),
            access_allowed: true,
            api_key_is_standalone: false,
        },
        requested_model: "claude-sonnet-4-5".to_string(),
        auth_snapshot: sample_auth_snapshot(),
        required_capabilities: None,
        request_auth_channel: None,
        client_surface: None,
        gateway_credential_carrier: None,
        client_session_affinity: None,
        provider_outbound_context: None,
        routing_policy: None,
        routing_trace_seed: None,
        routing_context: None,
        model_directive_policy: Default::default(),
    }
}

fn sample_transport(api_format: &str, endpoint_id: &str) -> GatewayProviderTransportSnapshot {
    GatewayProviderTransportSnapshot {
        provider: GatewayProviderTransportProvider {
            id: "provider-1".to_string(),
            name: "provider".to_string(),
            provider_type: "custom".to_string(),
            website: None,
            is_active: true,
            keep_priority_on_conversion: false,
            enable_format_conversion: true,
            concurrent_limit: None,
            max_retries: None,
            proxy: None,
            request_timeout_secs: None,
            stream_first_byte_timeout_secs: None,
            config: None,
        },
        endpoint: GatewayProviderTransportEndpoint {
            id: endpoint_id.to_string(),
            provider_id: "provider-1".to_string(),
            api_format: api_format.to_string(),
            api_family: Some(
                api_format
                    .split_once(':')
                    .map(|(family, _)| family)
                    .unwrap_or(api_format)
                    .to_string(),
            ),
            endpoint_kind: Some("chat".to_string()),
            is_active: true,
            base_url: "https://api.example.test".to_string(),
            header_rules: None,
            body_rules: None,
            max_retries: None,
            custom_path: None,
            config: None,
            format_acceptance_config: if api_format == "openai:chat" {
                Some(json!({
                    "enabled": true,
                    "accept_formats": ["claude:messages"],
                }))
            } else {
                None
            },
            proxy: None,
        },
        key: GatewayProviderTransportKey {
            id: "key-1".to_string(),
            provider_id: "provider-1".to_string(),
            name: "key".to_string(),
            auth_type: "api_key".to_string(),
            is_active: true,
            api_formats: Some(vec![
                "claude:messages".to_string(),
                "openai:chat".to_string(),
            ]),
            auth_type_by_format: None,
            allow_auth_channel_mismatch_formats: None,
            allowed_models: None,
            capabilities: None,
            rate_multipliers: None,
            global_priority_by_format: Some(json!({
                "claude:messages": 1,
                "openai:chat": 1,
            })),
            expires_at_unix_secs: None,
            proxy: None,
            fingerprint: None,
            upstream_metadata: None,
            decrypted_api_key: "sk-upstream".to_string(),
            decrypted_auth_config: None,
        },
    }
}

fn sample_candidate(
    api_format: &str,
    endpoint_id: &str,
) -> SchedulerMinimalCandidateSelectionCandidate {
    SchedulerMinimalCandidateSelectionCandidate {
        provider_id: "provider-1".to_string(),
        provider_name: "provider".to_string(),
        provider_type: "custom".to_string(),
        provider_priority: 1,
        endpoint_id: endpoint_id.to_string(),
        endpoint_api_format: api_format.to_string(),
        key_id: "key-1".to_string(),
        key_name: "key".to_string(),
        key_auth_type: "api_key".to_string(),
        key_internal_priority: 1,
        key_global_priority_for_format: Some(1),
        key_capabilities: None,
        model_id: format!("model-{endpoint_id}"),
        global_model_id: "global-model-1".to_string(),
        global_model_name: "claude-sonnet-4-5".to_string(),
        selected_provider_model_name: if api_format == "claude:messages" {
            "claude-sonnet-4-5-upstream".to_string()
        } else {
            "gpt-4o-upstream".to_string()
        },
        supports_streaming: true,
        mapping_matched_model: None,
    }
}

fn sample_attempt(
    api_format: &str,
    endpoint_id: &str,
    candidate_index: u32,
) -> LocalExecutionCandidateAttempt {
    LocalExecutionCandidateAttempt {
        eligible: EligibleLocalExecutionCandidate {
            kind: LocalExecutionCandidateKind::SingleKey,
            candidate: sample_candidate(api_format, endpoint_id),
            transport: Arc::new(sample_transport(api_format, endpoint_id)),
            provider_api_format: api_format.to_string(),
            orchestration: LocalExecutionCandidateMetadata::default(),
            ranking: None,
        },
        candidate_index,
        retry_index: 0,
        candidate_id: format!("candidate-{candidate_index}"),
    }
}

fn sample_gemini_cli_attempt(candidate_index: u32) -> LocalExecutionCandidateAttempt {
    let mut transport = sample_transport("gemini:generate_content", "endpoint-gemini-cli");
    transport.provider.provider_type = "gemini_cli".to_string();
    transport.provider.name = "gemini".to_string();
    transport.endpoint.base_url = "https://cloudcode-pa.googleapis.com".to_string();
    transport.endpoint.custom_path = Some("/v1internal:{action}".to_string());
    transport.endpoint.endpoint_kind = Some("generate_content".to_string());
    transport.key.auth_type = "bearer".to_string();
    transport.key.api_formats = Some(vec!["gemini:generate_content".to_string()]);
    transport.key.global_priority_by_format = Some(json!({
        "gemini:generate_content": 1,
    }));
    transport.key.upstream_metadata = Some(json!({
        "gemini_cli": {
            "project_id": "test-project"
        }
    }));

    let mut candidate = sample_candidate("gemini:generate_content", "endpoint-gemini-cli");
    candidate.provider_name = "gemini".to_string();
    candidate.provider_type = "gemini_cli".to_string();
    candidate.key_auth_type = "bearer".to_string();
    candidate.selected_provider_model_name = "gemini-2.5-pro".to_string();
    candidate.global_model_name = "gemini-2.5-pro".to_string();

    LocalExecutionCandidateAttempt {
        eligible: EligibleLocalExecutionCandidate {
            kind: LocalExecutionCandidateKind::SingleKey,
            candidate,
            transport: Arc::new(transport),
            provider_api_format: "gemini:generate_content".to_string(),
            orchestration: LocalExecutionCandidateMetadata::default(),
            ranking: None,
        },
        candidate_index,
        retry_index: 0,
        candidate_id: format!("candidate-{candidate_index}"),
    }
}

fn claude_stream_spec() -> LocalStandardSpec {
    LocalStandardSpec {
        api_format: "claude:messages",
        decision_kind: "claude_chat_stream",
        report_kind: "claude_chat_stream_success",
        family: LocalStandardSourceFamily::Standard,
        mode: LocalStandardSourceMode::Chat,
        require_streaming: true,
    }
}

#[tokio::test]
async fn standard_family_builds_same_format_candidate_before_cross_format_candidate() {
    let state = crate::AppState::new().expect("state should build");
    let request = http::Request::builder()
        .method("POST")
        .uri("/v1/messages?beta=true")
        .header(http::header::CONTENT_TYPE, "application/json")
        .body(())
        .expect("request should build");
    let (parts, _) = request.into_parts();
    let body_json = json!({
        "model": "claude-sonnet-4-5",
        "messages": [{"role": "user", "content": "hello"}],
        "max_tokens": 32,
        "stream": true
    });
    let input = sample_input();

    let payload = maybe_build_local_standard_decision_payload_for_candidate(
        &state,
        &parts,
        "trace-standard-same-format-first",
        &body_json,
        &input,
        sample_attempt("claude:messages", "endpoint-claude", 0),
        claude_stream_spec(),
    )
    .await
    .expect("same-format candidate should not fail routing mutation")
    .expect("same-format candidate should build a standard-family payload");

    assert_eq!(payload.endpoint_id.as_deref(), Some("endpoint-claude"));
    assert_eq!(
        payload.execution_strategy.as_deref(),
        Some("local_same_format")
    );
    assert_eq!(payload.conversion_mode.as_deref(), Some("none"));
    assert_eq!(
        payload.provider_api_format.as_deref(),
        Some("claude:messages")
    );
    assert_eq!(
        payload.client_api_format.as_deref(),
        Some("claude:messages")
    );
    assert_eq!(
        payload
            .provider_request_body
            .as_ref()
            .and_then(|body| body.get("model"))
            .and_then(serde_json::Value::as_str),
        Some("claude-sonnet-4-5-upstream")
    );

    let cross_format_payload = maybe_build_local_standard_decision_payload_for_candidate(
        &state,
        &parts,
        "trace-standard-same-format-first",
        &body_json,
        &input,
        sample_attempt("openai:chat", "endpoint-openai-chat", 1),
        claude_stream_spec(),
    )
    .await
    .expect("cross-format candidate should not fail routing mutation")
    .expect("cross-format candidate should still build after the same-format candidate");

    assert_eq!(
        cross_format_payload.endpoint_id.as_deref(),
        Some("endpoint-openai-chat")
    );
    assert_eq!(
        cross_format_payload.execution_strategy.as_deref(),
        Some("local_cross_format")
    );
    assert_eq!(
        cross_format_payload.conversion_mode.as_deref(),
        Some("bidirectional")
    );
}

#[tokio::test]
async fn standard_family_wraps_gemini_cli_cross_format_body_in_v1internal_envelope() {
    let state = crate::AppState::new().expect("state should build");
    let request = http::Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header(http::header::CONTENT_TYPE, "application/json")
        .body(())
        .expect("request should build");
    let (parts, _) = request.into_parts();
    let body_json = json!({
        "model": "gemini-2.5-pro",
        "messages": [{"role": "user", "content": "hello"}],
        "temperature": 0.2,
        "stream": true
    });
    let mut input = sample_input();
    input.requested_model = "gemini-2.5-pro".to_string();
    let spec = LocalStandardSpec {
        api_format: "openai:chat",
        decision_kind: "openai_chat_stream",
        report_kind: "openai_chat_stream_success",
        family: LocalStandardSourceFamily::Standard,
        mode: LocalStandardSourceMode::Chat,
        require_streaming: true,
    };

    let payload = maybe_build_local_standard_decision_payload_for_candidate(
        &state,
        &parts,
        "trace-gemini-cli-cross-format",
        &body_json,
        &input,
        sample_gemini_cli_attempt(0),
        spec,
    )
    .await
    .expect("cross-format candidate should not fail routing mutation")
    .expect("gemini_cli candidate should build a payload");

    assert_eq!(
        payload.upstream_url.as_deref(),
        Some("https://cloudcode-pa.googleapis.com/v1internal:streamGenerateContent?alt=sse")
    );
    assert_eq!(
        payload.execution_strategy.as_deref(),
        Some("local_cross_format")
    );
    assert_eq!(
        payload.provider_api_format.as_deref(),
        Some("gemini:generate_content")
    );
    assert_eq!(
        payload
            .provider_request_headers
            .get("user-agent")
            .map(String::as_str),
        Some(crate::execution::serving::transport::GEMINI_CLI_USER_AGENT)
    );

    let provider_body = payload
        .provider_request_body
        .as_ref()
        .expect("provider request body should be present");
    assert_eq!(provider_body["model"], "gemini-2.5-pro");
    assert_eq!(provider_body["project"], "test-project");
    assert_eq!(
        provider_body["user_prompt_id"],
        "trace-gemini-cli-cross-format"
    );
    assert!(provider_body.get("contents").is_none());
    assert!(provider_body.get("generationConfig").is_none());
    assert!(provider_body["request"].get("contents").is_some());

    let report_context = payload
        .report_context
        .as_ref()
        .expect("report context should be present");
    assert_eq!(
        report_context
            .get("envelope_name")
            .and_then(|value| value.as_str()),
        Some(crate::execution::serving::transport::GEMINI_CLI_V1INTERNAL_ENVELOPE_NAME)
    );
}
