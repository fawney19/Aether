use super::*;
use aether_provider_transport::snapshot::{
    GatewayProviderTransportEndpoint, GatewayProviderTransportKey,
    GatewayProviderTransportProvider, GatewayProviderTransportSnapshot,
};
use aether_scheduling_selection::SchedulerMinimalCandidateSelectionCandidate;

fn sample_auth_snapshot() -> crate::execution::serving::GatewayAuthApiKeySnapshot {
    crate::execution::serving::GatewayAuthApiKeySnapshot {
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

fn sample_input() -> LocalOpenAiChatDecisionInput {
    LocalOpenAiChatDecisionInput {
        auth_context: crate::execution::serving::ExecutionRuntimeAuthContext {
            user_id: "user-1".to_string(),
            api_key_id: "api-key-1".to_string(),
            username: Some("alice".to_string()),
            api_key_name: Some("default".to_string()),
            balance_remaining: Some(10.0),
            access_allowed: true,
            api_key_is_standalone: false,
        },
        requested_model: "gemini-2.5-pro".to_string(),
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

fn sample_gemini_cli_transport() -> GatewayProviderTransportSnapshot {
    GatewayProviderTransportSnapshot {
        provider: GatewayProviderTransportProvider {
            id: "provider-1".to_string(),
            name: "gemini".to_string(),
            provider_type: "gemini_cli".to_string(),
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
            id: "endpoint-1".to_string(),
            provider_id: "provider-1".to_string(),
            api_format: "gemini:generate_content".to_string(),
            api_family: Some("gemini".to_string()),
            endpoint_kind: Some("generate_content".to_string()),
            is_active: true,
            base_url: "https://cloudcode-pa.googleapis.com".to_string(),
            header_rules: None,
            body_rules: None,
            max_retries: None,
            custom_path: Some("/v1internal:{action}".to_string()),
            config: None,
            format_acceptance_config: None,
            proxy: None,
        },
        key: GatewayProviderTransportKey {
            id: "key-1".to_string(),
            provider_id: "provider-1".to_string(),
            name: "key".to_string(),
            auth_type: "bearer".to_string(),
            is_active: true,
            api_formats: Some(vec!["gemini:generate_content".to_string()]),
            auth_type_by_format: None,
            allow_auth_channel_mismatch_formats: None,
            allowed_models: None,
            capabilities: None,
            rate_multipliers: None,
            global_priority_by_format: Some(json!({
                "gemini:generate_content": 1,
            })),
            expires_at_unix_secs: None,
            proxy: None,
            fingerprint: None,
            upstream_metadata: Some(json!({
                "gemini_cli": {
                    "project_id": "test-project"
                }
            })),
            decrypted_api_key: "oauth-access-token".to_string(),
            decrypted_auth_config: None,
        },
    }
}

fn sample_gemini_cli_eligible() -> EligibleLocalExecutionCandidate {
    EligibleLocalExecutionCandidate {
            kind: crate::execution::serving::planner::candidate_resolution::LocalExecutionCandidateKind::SingleKey,
            candidate: SchedulerMinimalCandidateSelectionCandidate {
                provider_id: "provider-1".to_string(),
                provider_name: "gemini".to_string(),
                provider_type: "gemini_cli".to_string(),
                provider_priority: 1,
                endpoint_id: "endpoint-1".to_string(),
                endpoint_api_format: "gemini:generate_content".to_string(),
                key_id: "key-1".to_string(),
                key_name: "key".to_string(),
                key_auth_type: "bearer".to_string(),
                key_internal_priority: 1,
                key_global_priority_for_format: Some(1),
                key_capabilities: None,
                model_id: "model-1".to_string(),
                global_model_id: "global-model-1".to_string(),
                global_model_name: "gemini-2.5-pro".to_string(),
                selected_provider_model_name: "gemini-2.5-pro".to_string(),
                supports_streaming: true,
                mapping_matched_model: None,
            },
            transport: Arc::new(sample_gemini_cli_transport()),
            provider_api_format: "gemini:generate_content".to_string(),
            orchestration: crate::execution::orchestration::LocalExecutionCandidateMetadata::default(),
            ranking: None,
        }
}

fn sample_antigravity_transport() -> GatewayProviderTransportSnapshot {
    let mut transport = sample_gemini_cli_transport();
    transport.provider.name = "antigravity".to_string();
    transport.provider.provider_type = "antigravity".to_string();
    transport.endpoint.base_url = "https://antigravity.googleapis.com".to_string();
    transport.endpoint.custom_path = None;
    transport.key.auth_type = "bearer".to_string();
    transport.key.decrypted_api_key = "imported-antigravity-token".to_string();
    transport.key.upstream_metadata = None;
    transport.key.decrypted_auth_config = Some(
        json!({
            "provider_type": "antigravity",
            "project_id": "test-antigravity-project",
            "client_version": "1.2.3",
            "session_id": "sess-antigravity-chat",
            "access_token_import_temporary": true,
            "headers": {
                "Authorization": "Bearer imported-antigravity-token"
            }
        })
        .to_string(),
    );
    transport
}

fn sample_antigravity_eligible() -> EligibleLocalExecutionCandidate {
    let mut eligible = sample_gemini_cli_eligible();
    eligible.candidate.provider_name = "antigravity".to_string();
    eligible.candidate.provider_type = "antigravity".to_string();
    eligible.transport = Arc::new(sample_antigravity_transport());
    eligible
}

fn sample_openai_chat_eligible(provider_type: &str) -> EligibleLocalExecutionCandidate {
    let mut transport = sample_gemini_cli_transport();
    transport.provider.name = provider_type.to_string();
    transport.provider.provider_type = provider_type.to_string();
    transport.endpoint.api_format = "openai:chat".to_string();
    transport.endpoint.api_family = Some("openai".to_string());
    transport.endpoint.endpoint_kind = Some("chat_completions".to_string());
    transport.endpoint.base_url = if provider_type == "grok" {
        "https://grok.com".to_string()
    } else {
        "https://api.openai.test".to_string()
    };
    transport.endpoint.custom_path = None;
    transport.key.api_formats = Some(vec!["openai:chat".to_string()]);
    transport.key.upstream_metadata = None;
    if provider_type == "grok" {
        transport.key.auth_type = "oauth".to_string();
        transport.key.decrypted_api_key.clear();
        transport.key.decrypted_auth_config =
            Some(json!({ "sso_token": "test-session" }).to_string());
    } else {
        transport.key.auth_type = "bearer".to_string();
        transport.key.decrypted_api_key = "test-api-key".to_string();
        transport.key.decrypted_auth_config = None;
    }

    let mut eligible = sample_gemini_cli_eligible();
    eligible.candidate.provider_name = provider_type.to_string();
    eligible.candidate.provider_type = provider_type.to_string();
    eligible.candidate.endpoint_api_format = "openai:chat".to_string();
    eligible.candidate.global_model_name = "gpt-5.6-sol".to_string();
    eligible.candidate.selected_provider_model_name = "gpt-5.6-sol".to_string();
    eligible.transport = Arc::new(transport);
    eligible.provider_api_format = "openai:chat".to_string();
    eligible
}

fn sample_custom_deepseek_responses_transport() -> GatewayProviderTransportSnapshot {
    let mut transport = sample_gemini_cli_transport();
    transport.provider.name = "deepseek".to_string();
    transport.provider.provider_type = "custom".to_string();
    transport.endpoint.api_format = "openai:responses".to_string();
    transport.endpoint.api_family = Some("openai".to_string());
    transport.endpoint.endpoint_kind = Some("responses".to_string());
    transport.endpoint.base_url = "https://api.deepseek.com/v1".to_string();
    transport.endpoint.custom_path = None;
    transport.key.api_formats = Some(vec!["openai:responses".to_string()]);
    transport.key.auth_type = "bearer".to_string();
    transport.key.decrypted_api_key = "test-api-key".to_string();
    transport.key.decrypted_auth_config = None;
    transport.key.upstream_metadata = None;
    transport
}

fn sample_custom_directive_input() -> LocalOpenAiChatDecisionInput {
    let mut input = sample_input();
    input.requested_model = "gpt-5.6-sol-high".to_string();
    input.model_directive_policy =
        crate::state::system_features::ModelDirectivePolicySnapshot::from_config_values(
            Some(&json!(true)),
            Some(&json!({
                "reasoning_effort": {
                    "api_formats": {
                        "openai:chat": {
                            "suffixes": ["high"],
                            "mappings": {
                                "high": {
                                    "reasoning_effort": "low",
                                    "stream": false
                                }
                            }
                        }
                    }
                }
            })),
        );
    input
}

#[test]
fn responses_shaped_chat_request_preserves_deepseek_opaque_reasoning_at_finalization() {
    let reasoning_items = (0..66)
        .map(|index| {
            json!({
                "type": "reasoning",
                "encrypted_content": format!("opaque-deepseek-state-{index}"),
                "content": [{
                    "type": "reasoning_text",
                    "text": format!("provider thinking state {index}")
                }],
                "future_capability": {"preserve": true}
            })
        })
        .collect::<Vec<_>>();
    let original_body = json!({
        "model": "deepseek-v4-flash",
        "input": reasoning_items
    });
    let transport = sample_custom_deepseek_responses_transport();
    let mut provider_body = build_cross_format_openai_chat_request_body(
        &original_body,
        "deepseek-v4-flash",
        "custom",
        "openai:responses",
        false,
        false,
        None,
        None,
        &http::HeaderMap::new(),
        false,
        false,
    )
    .expect("Responses-shaped chat request should build");

    assert!(finalize_openai_chat_provider_request_body(
        &mut provider_body,
        None,
        "openai:responses",
        false,
        false,
        &original_body,
        &transport,
        "deepseek-v4-flash",
    )
    .is_none());
    let input = provider_body["input"].as_array().expect("provider input");
    assert_eq!(input.len(), 66);
    assert_eq!(input[0]["type"], "reasoning");
    assert_eq!(input[0]["content"][0]["type"], "reasoning_text");
    assert_eq!(input[0]["future_capability"]["preserve"], true);
}

fn sample_alias_max_directive_input() -> LocalOpenAiChatDecisionInput {
    let mut input = sample_input();
    input.requested_model = "deployment-alias-max".to_string();
    input.model_directive_policy =
        crate::state::system_features::ModelDirectivePolicySnapshot::from_config_values(
            Some(&json!(true)),
            None,
        );
    input
}

#[tokio::test]
async fn alias_reasoning_directive_is_constrained_by_the_mapped_openai_model() {
    let state = AppState::new().expect("state should build");
    let request = http::Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header(http::header::CONTENT_TYPE, "application/json")
        .body(())
        .expect("request should build");
    let (parts, _) = request.into_parts();
    let body_json = json!({
        "model": "deployment-alias-max",
        "messages": [{"role": "user", "content": "hello"}]
    });

    let mut supported = sample_openai_chat_eligible("custom");
    supported.candidate.selected_provider_model_name = "gpt-5.6-sol".to_string();
    let payload = resolve_local_openai_chat_candidate_payload_parts(
        &state,
        &parts,
        "trace-alias-max-gpt-5.6-sol",
        &body_json,
        &sample_alias_max_directive_input(),
        None,
        &supported,
        0,
        "candidate-0",
        "openai_chat_sync",
        "openai_chat_sync_success",
        false,
    )
    .await
    .expect("candidate resolution should not fail")
    .expect("GPT-5.6 candidate should build a payload");
    assert_eq!(payload.provider_request_body["reasoning_effort"], "max");

    let mut unsupported = sample_openai_chat_eligible("custom");
    unsupported.candidate.selected_provider_model_name = "gpt-5.4".to_string();
    let payload = resolve_local_openai_chat_candidate_payload_parts(
        &state,
        &parts,
        "trace-alias-max-gpt-5.4",
        &body_json,
        &sample_alias_max_directive_input(),
        None,
        &unsupported,
        0,
        "candidate-0",
        "openai_chat_sync",
        "openai_chat_sync_success",
        false,
    )
    .await
    .expect("candidate resolution should not fail");
    assert!(payload.is_none(), "GPT-5.4 must reject the max directive");
}

#[tokio::test]
async fn custom_policy_suffix_patch_is_applied_after_candidate_mapping() {
    let state = AppState::new().expect("state should build");
    let request = http::Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header(http::header::CONTENT_TYPE, "application/json")
        .body(())
        .expect("request should build");
    let (parts, _) = request.into_parts();
    let body_json = json!({
        "model": "deployment-alias-VendorFuture",
        "messages": [{"role": "user", "content": "hello"}]
    });
    let mut input = sample_input();
    input.requested_model = "deployment-alias-VendorFuture".to_string();
    input.model_directive_policy =
        crate::state::system_features::ModelDirectivePolicySnapshot::from_config_values(
            Some(&json!(true)),
            Some(&json!({
                "reasoning_effort": {
                    "api_formats": {
                        "openai:chat": {
                            "suffixes": ["VendorFuture"],
                            "mappings": {
                                "VendorFuture": {
                                    "reasoning_effort": "high"
                                }
                            }
                        }
                    }
                }
            })),
        );
    let payload = resolve_local_openai_chat_candidate_payload_parts(
        &state,
        &parts,
        "trace-custom-policy-suffix",
        &body_json,
        &input,
        None,
        &sample_openai_chat_eligible("custom"),
        0,
        "candidate-0",
        "openai_chat_sync",
        "openai_chat_sync_success",
        false,
    )
    .await
    .expect("candidate resolution should not fail")
    .expect("custom directive candidate should build a payload");

    assert_eq!(payload.provider_request_body["model"], "gpt-5.6-sol");
    assert_eq!(payload.provider_request_body["reasoning_effort"], "high");
}

#[tokio::test]
async fn same_format_and_grok_chat_apply_the_same_custom_directive_finalization() {
    let state = AppState::new().expect("state should build");
    let request = http::Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header(http::header::CONTENT_TYPE, "application/json")
        .body(())
        .expect("request should build");
    let (parts, _) = request.into_parts();
    let body_json = json!({
        "model": "gpt-5.6-sol-high",
        "messages": [{"role": "user", "content": "hello"}],
        "stream": true
    });

    for provider_type in ["custom", "grok"] {
        let payload = resolve_local_openai_chat_candidate_payload_parts(
            &state,
            &parts,
            &format!("trace-directive-{provider_type}"),
            &body_json,
            &sample_custom_directive_input(),
            None,
            &sample_openai_chat_eligible(provider_type),
            0,
            "candidate-0",
            OPENAI_CHAT_STREAM_PLAN_KIND,
            "openai_chat_stream_success",
            true,
        )
        .await
        .expect("candidate resolution should not fail")
        .expect("same-format candidate should build a payload");

        assert_eq!(
            payload.provider_request_body["reasoning_effort"], "low",
            "custom mapping must be authoritative for {provider_type}"
        );
        assert_eq!(
            payload.provider_request_body["stream"], true,
            "stream policy must be re-applied after mapping for {provider_type}"
        );
    }
}

#[tokio::test]
async fn openai_chat_to_gemini_cli_wraps_cross_format_body_in_v1internal_envelope() {
    let state = AppState::new().expect("state should build");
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
        "generationConfig": {"temperature": 0.2},
        "stream": true
    });

    let payload = resolve_local_openai_chat_candidate_payload_parts(
        &state,
        &parts,
        "trace-openai-chat-gemini-cli",
        &body_json,
        &sample_input(),
        None,
        &sample_gemini_cli_eligible(),
        0,
        "candidate-0",
        OPENAI_CHAT_STREAM_PLAN_KIND,
        "openai_chat_stream_success",
        true,
    )
    .await
    .expect("candidate resolution should not fail")
    .expect("gemini_cli candidate should build a payload");

    assert_eq!(
        payload.upstream_url,
        "https://cloudcode-pa.googleapis.com/v1internal:streamGenerateContent?alt=sse"
    );
    assert_eq!(
        payload.envelope_name,
        Some(GEMINI_CLI_V1INTERNAL_ENVELOPE_NAME)
    );
    assert_eq!(
        payload
            .provider_request_headers
            .get("user-agent")
            .map(String::as_str),
        Some(crate::execution::serving::transport::GEMINI_CLI_USER_AGENT)
    );
    assert_eq!(payload.provider_request_body["model"], "gemini-2.5-pro");
    assert_eq!(payload.provider_request_body["project"], "test-project");
    assert_eq!(
        payload.provider_request_body["user_prompt_id"],
        "trace-openai-chat-gemini-cli"
    );
    assert!(payload.provider_request_body.get("contents").is_none());
    assert!(payload
        .provider_request_body
        .get("generationConfig")
        .is_none());
    assert!(payload.provider_request_body["request"]
        .get("contents")
        .is_some());
}

#[tokio::test]
async fn openai_chat_to_antigravity_wraps_cross_format_body_in_v1internal_envelope() {
    let state = AppState::new().expect("state should build");
    let request = http::Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header(http::header::CONTENT_TYPE, "application/json")
        .body(())
        .expect("request should build");
    let (parts, _) = request.into_parts();
    let body_json = json!({
        "model": "gemini-3.5-flash",
        "messages": [{"role": "user", "content": "hello"}],
        "stream": true
    });

    let payload = resolve_local_openai_chat_candidate_payload_parts(
        &state,
        &parts,
        "trace-openai-chat-antigravity",
        &body_json,
        &sample_input(),
        None,
        &sample_antigravity_eligible(),
        0,
        "candidate-0",
        OPENAI_CHAT_STREAM_PLAN_KIND,
        "openai_chat_stream_success",
        true,
    )
    .await
    .expect("candidate resolution should not fail")
    .expect("antigravity candidate should build a payload");

    assert_eq!(
        payload.upstream_url,
        "https://antigravity.googleapis.com/v1internal:streamGenerateContent?alt=sse"
    );
    assert_eq!(payload.envelope_name, Some("antigravity:v1internal"));
    assert_eq!(
        payload
            .provider_request_headers
            .get("authorization")
            .map(String::as_str),
        Some("Bearer imported-antigravity-token")
    );
    assert_eq!(
        payload
            .provider_request_headers
            .get("x-client-name")
            .map(String::as_str),
        Some("antigravity")
    );
    assert_eq!(
        payload
            .provider_request_headers
            .get("x-client-version")
            .map(String::as_str),
        Some("4.3.0")
    );
    assert_eq!(
        payload
            .provider_request_headers
            .get("x-vscode-sessionid")
            .map(String::as_str),
        Some("sess-antigravity-chat")
    );
    assert_eq!(
        payload.provider_request_body["project"],
        "test-antigravity-project"
    );
    assert_eq!(
        payload.provider_request_body["requestId"],
        "trace-openai-chat-antigravity"
    );
    assert_eq!(payload.provider_request_body["model"], "gemini-2.5-pro");
    assert_eq!(
        payload.provider_request_body["userAgent"],
        "vscode/1.X.X (Antigravity/4.3.0)"
    );
    assert!(payload.provider_request_body.get("requestType").is_none());
    assert!(payload.provider_request_body.get("contents").is_none());
    assert!(payload.provider_request_body["request"]
        .get("contents")
        .is_some());
    assert!(payload.provider_request_body["request"]
        .get("model")
        .is_none());
}

#[test]
fn chatgpt_web_chat_image_bridge_body_uses_internal_web_shape() {
    let body_json = json!({
        "model": "gpt-image-2",
        "messages": [
            {"role": "system", "content": "Use crisp vector-like shapes."},
            {
                "role": "user",
                "content": [
                    {"type": "text", "text": "Draw a glass city"},
                    {"type": "image_url", "image_url": {"url": "https://example.com/ref.png"}}
                ]
            }
        ],
        "size": "1536x1024",
        "output_format": "webp",
        "web_model": "gpt-5-image-test"
    });

    let (provider_body, summary) =
        build_chatgpt_web_image_provider_body_from_openai_chat_body(&body_json, "gpt-image-2")
            .expect("chat image body should convert");

    assert_eq!(provider_body["operation"], "edit");
    assert_eq!(provider_body["model"], "gpt-image-2");
    assert_eq!(provider_body["web_model"], "gpt-5-image-test");
    assert_eq!(
        provider_body["prompt"],
        "Use crisp vector-like shapes.\nDraw a glass city"
    );
    assert_eq!(provider_body["size"], "1536x1024");
    assert_eq!(provider_body["ratio"], "3:2");
    assert_eq!(provider_body["output_format"], "webp");
    assert_eq!(provider_body["images"][0], "https://example.com/ref.png");
    assert_eq!(summary["operation"], "edit");
    assert_eq!(summary["output_format"], "webp");
}

#[test]
fn openai_chat_image_bridge_builds_images_api_body() {
    let body_json = json!({
        "model": "gpt-image-2",
        "messages": [
            {"role": "user", "content": "Draw a glass city"}
        ],
        "size": "1024x1024",
        "output_format": "png"
    });

    let (provider_body, summary) =
        build_openai_image_provider_body_from_openai_chat_body(&body_json, "gpt-image-2", true)
            .expect("chat image body should convert");

    assert_eq!(provider_body["model"], "gpt-image-2");
    assert_eq!(provider_body["prompt"], "Draw a glass city");
    assert_eq!(provider_body["size"], "1024x1024");
    assert_eq!(provider_body["output_format"], "png");
    assert_eq!(provider_body["stream"], true);
    assert!(provider_body.get("tools").is_none());
    assert!(provider_body.get("input").is_none());
    assert_eq!(summary["operation"], "generate");
    assert_eq!(summary["output_format"], "png");

    let (sync_provider_body, _) =
        build_openai_image_provider_body_from_openai_chat_body(&body_json, "gpt-image-2", false)
            .expect("chat image body should convert for a sync upstream");
    assert!(sync_provider_body.get("stream").is_none());
}
