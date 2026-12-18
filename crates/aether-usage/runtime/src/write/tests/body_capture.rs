use super::*;

#[test]
fn sync_terminal_usage_preserves_overdeep_request_payloads_for_repo_body_storage() {
    const DEEP_NESTED_LEVELS: usize = MAX_USAGE_CAPTURE_DEPTH + 8;
    let mut nested = Value::String("leaf".to_string());
    for depth in 0..DEEP_NESTED_LEVELS {
        nested = json!({
            "depth": depth,
            "child": nested
        });
    }

    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-sync-usage-deep-1".to_string(),
        candidate_id: Some("cand-sync-usage-deep-1".to_string()),
        provider_name: Some("Codex Proxy".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/messages".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"model": "gpt-5.4"})),
        stream: false,
        client_api_format: "claude:messages".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.4".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let payload = GatewaySyncReportRequest {
        trace_id: "trace-sync-usage-deep-1".to_string(),
        report_kind: "claude_cli_sync_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "claude:messages",
            "provider_api_format": "openai:responses",
            "needs_conversion": true,
            "original_request_body": nested,
            "provider_request_body": {"input": "safe"}
        })),
        status_code: 200,
        headers: BTreeMap::new(),
        body_json: Some(json!({"id": "resp-1"})),
        body_base64: None,
        client_body_json: Some(json!({"type": "message"})),
        telemetry: None,
    };

    let event = build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("terminal usage should build");

    assert_eq!(
        event.data.request_body,
        payload
            .report_context
            .as_ref()
            .and_then(|value| value.get("original_request_body"))
            .cloned()
    );
    assert_eq!(
        event.data.provider_request_body,
        Some(json!({"input": "safe"}))
    );
}

#[test]
fn usage_body_capture_redacts_nested_provider_secrets() {
    let masked = mask_sensitive_body_fields(json!({
        "metadata": {
            "apiKey": "devin-session-token$secret-value",
            "nested": {
                "sessionToken": "session-token-secret"
            }
        },
        "password": "plain-password",
        "messages": [{"content": "safe text"}]
    }));

    assert_ne!(
        masked.pointer("/metadata/apiKey").and_then(Value::as_str),
        Some("devin-session-token$secret-value")
    );
    assert_ne!(
        masked
            .pointer("/metadata/nested/sessionToken")
            .and_then(Value::as_str),
        Some("session-token-secret")
    );
    assert_ne!(
        masked.get("password").and_then(Value::as_str),
        Some("plain-password")
    );
    assert_eq!(
        masked
            .pointer("/messages/0/content")
            .and_then(Value::as_str),
        Some("safe text")
    );
}

#[test]
fn usage_body_capture_preserves_token_limits_and_counts() {
    let masked = mask_sensitive_body_fields(json!({
        "max_token": 4096,
        "max_tokens": 128000,
        "max_completion_tokens": 128000,
        "max_output_tokens": 64000,
        "usage": {
            "prompt_tokens": 1,
            "completion_tokens": 2,
            "total_tokens": 3,
            "promptTokenCount": 4,
            "candidatesTokenCount": 5
        },
        "generationConfig": {
            "maxOutputTokens": 8192,
            "maxOutputToken": 4096
        },
        "metadata": {
            "access_token": "secret-access-token-value",
            "authToken": "secret-auth-token-value",
            "token": "secret-token-value"
        }
    }));

    assert_eq!(masked.get("max_token"), Some(&json!(4096)));
    assert_eq!(masked.get("max_tokens"), Some(&json!(128000)));
    assert_eq!(masked.get("max_completion_tokens"), Some(&json!(128000)));
    assert_eq!(masked.get("max_output_tokens"), Some(&json!(64000)));
    assert_eq!(masked.pointer("/usage/prompt_tokens"), Some(&json!(1)));
    assert_eq!(masked.pointer("/usage/completion_tokens"), Some(&json!(2)));
    assert_eq!(masked.pointer("/usage/total_tokens"), Some(&json!(3)));
    assert_eq!(masked.pointer("/usage/promptTokenCount"), Some(&json!(4)));
    assert_eq!(
        masked.pointer("/usage/candidatesTokenCount"),
        Some(&json!(5))
    );
    assert_eq!(
        masked.pointer("/generationConfig/maxOutputTokens"),
        Some(&json!(8192))
    );
    assert_eq!(
        masked.pointer("/generationConfig/maxOutputToken"),
        Some(&json!(4096))
    );
    assert_ne!(
        masked
            .pointer("/metadata/access_token")
            .and_then(Value::as_str),
        Some("secret-access-token-value")
    );
    assert_ne!(
        masked
            .pointer("/metadata/authToken")
            .and_then(Value::as_str),
        Some("secret-auth-token-value")
    );
    assert_ne!(
        masked.pointer("/metadata/token").and_then(Value::as_str),
        Some("secret-token-value")
    );
}

#[test]
fn sync_terminal_usage_redacts_provider_request_body_secrets_from_context() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-sync-redact-provider-request-1".to_string(),
        candidate_id: Some("cand-sync-redact-provider-request-1".to_string()),
        provider_name: Some("Windsurf".to_string()),
        provider_id: "provider-windsurf".to_string(),
        endpoint_id: "endpoint-windsurf".to_string(),
        key_id: "key-windsurf".to_string(),
        method: "POST".to_string(),
        url: "https://server.codeium.com/exa.api_server_pb.ApiServerService/GetChatMessage"
            .to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"model": "windsurf-model"})),
        stream: false,
        client_api_format: "openai:chat".to_string(),
        provider_api_format: "openai:chat".to_string(),
        model_name: Some("windsurf-model".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let payload = GatewaySyncReportRequest {
        trace_id: "trace-sync-redact-provider-request-1".to_string(),
        report_kind: "openai_chat_sync_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:chat",
            "provider_api_format": "openai:chat",
            "provider_request_body": {
                "metadata": {
                    "apiKey": "devin-session-token$abc",
                    "sessionToken": "session-token-secret"
                },
                "message": "safe prompt"
            }
        })),
        status_code: 200,
        headers: BTreeMap::new(),
        body_json: Some(json!({"id": "resp_1", "choices": []})),
        client_body_json: None,
        body_base64: None,
        telemetry: None,
    };

    let event = build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("terminal usage should build");
    let provider_request = event
        .data
        .provider_request_body
        .as_ref()
        .expect("provider request body should be captured");

    assert_ne!(
        provider_request
            .pointer("/metadata/apiKey")
            .and_then(Value::as_str),
        Some("devin-session-token$abc")
    );
    assert_ne!(
        provider_request
            .pointer("/metadata/sessionToken")
            .and_then(Value::as_str),
        Some("session-token-secret")
    );
    assert_eq!(
        provider_request.pointer("/message").and_then(Value::as_str),
        Some("safe prompt")
    );
}
