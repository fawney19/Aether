use super::*;

#[test]
fn sync_terminal_usage_does_not_fallback_request_body_to_plan_when_client_echo_is_absent() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-sync-no-client-echo-1".to_string(),
        candidate_id: Some("cand-sync-no-client-echo-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "gpt-5.4",
            "input": [{"role": "user", "content": "provider-side compiled body"}],
        })),
        stream: false,
        client_api_format: "claude:messages".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.4".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let payload = GatewaySyncReportRequest {
        trace_id: "trace-sync-no-client-echo-1".to_string(),
        report_kind: "claude_cli_sync_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "claude:messages",
            "provider_api_format": "openai:responses",
            "needs_conversion": true,
            "original_request_body": null,
        })),
        status_code: 200,
        headers: BTreeMap::new(),
        body_json: Some(json!({"id": "resp_1"})),
        client_body_json: None,
        body_base64: None,
        telemetry: None,
    };

    let event = build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert!(event.data.request_body.is_none());
    assert_eq!(
        event.data.provider_request_body,
        Some(json!({
            "model": "gpt-5.4",
            "input": [{"role": "user", "content": "provider-side compiled body"}],
        }))
    );
    let body_size = event
        .data
        .request_metadata
        .as_ref()
        .and_then(|metadata| metadata.get("body_size"))
        .and_then(Value::as_object)
        .expect("provider body size metadata should exist");
    assert!(body_size.get("provider_request_body").is_some());
    assert!(body_size.get("client_request_body").is_none());
    assert!(body_size.get("provider_over_client").is_none());
}

#[test]
fn openai_image_sync_terminal_usage_captures_request_and_response_bodies() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-openai-image-sync-body-1".to_string(),
        candidate_id: Some("cand-openai-image-sync-body-1".to_string()),
        provider_name: Some("Upstream Aether".to_string()),
        provider_id: "provider-aether-1".to_string(),
        endpoint_id: "endpoint-aether-1".to_string(),
        key_id: "key-aether-1".to_string(),
        method: "POST".to_string(),
        url: "https://upstream-aether.example/v1/images/generations".to_string(),
        headers: BTreeMap::from([("content-type".to_string(), "application/json".to_string())]),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "gpt-image-2-upstream",
            "prompt": "Draw a red kite",
            "size": "1024x1024",
            "n": 1,
            "response_format": "b64_json"
        })),
        stream: false,
        client_api_format: "openai:image".to_string(),
        provider_api_format: "openai:image".to_string(),
        model_name: Some("gpt-image-2".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let payload = GatewaySyncReportRequest {
        trace_id: "trace-openai-image-sync-body-1".to_string(),
        report_kind: "openai_image_sync_finalize".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:image",
            "provider_api_format": "openai:image",
            "needs_conversion": true,
            "original_request_body": {
                "model": "gpt-image-2",
                "prompt": "Draw a red kite",
                "size": "1024x1024",
                "response_format": "b64_json"
            },
            "provider_request_body": {
                "model": "gpt-image-2-upstream",
                "prompt": "Draw a red kite",
                "size": "1024x1024",
                "n": 1,
                "response_format": "b64_json"
            }
        })),
        status_code: 200,
        headers: BTreeMap::from([("content-type".to_string(), "application/json".to_string())]),
        body_json: Some(json!({
            "created": 1776839946,
            "data": [{
                "b64_json": "aGVsbG8=",
                "revised_prompt": "red kite"
            }],
            "usage": {
                "input_tokens": 11,
                "output_tokens": 22,
                "total_tokens": 33
            }
        })),
        client_body_json: None,
        body_base64: None,
        telemetry: None,
    };

    let event = build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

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
        payload
            .report_context
            .as_ref()
            .and_then(|value| value.get("provider_request_body"))
            .cloned()
    );
    assert_eq!(event.data.response_body, payload.body_json);
    assert!(event.data.client_response_body.is_none());
    assert_eq!(
        event.data.request_body_state,
        Some(UsageBodyCaptureState::Inline)
    );
    assert_eq!(
        event.data.provider_request_body_state,
        Some(UsageBodyCaptureState::Inline)
    );
    assert_eq!(
        event.data.response_body_state,
        Some(UsageBodyCaptureState::Inline)
    );
}

#[test]
fn sync_terminal_usage_applies_kiro_simulated_cache_context() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-sync-kiro-cache-context-1".to_string(),
        candidate_id: Some("cand-sync-kiro-cache-context-1".to_string()),
        provider_name: Some("Kiro".to_string()),
        provider_id: "provider-kiro-1".to_string(),
        endpoint_id: "endpoint-kiro-1".to_string(),
        key_id: "key-kiro-1".to_string(),
        method: "POST".to_string(),
        url: "https://kiro.example/generateAssistantResponse".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "claude-sonnet-4",
            "messages": [{"role": "user", "content": "hello kiro"}],
        })),
        stream: false,
        client_api_format: "claude:messages".to_string(),
        provider_api_format: "claude:messages".to_string(),
        model_name: Some("claude-sonnet-4".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let payload = GatewaySyncReportRequest {
        trace_id: "trace-sync-kiro-cache-context-1".to_string(),
        report_kind: "claude_cli_sync_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "claude:messages",
            "provider_api_format": "claude:messages",
            "provider_name": "Kiro",
            "model": "claude-sonnet-4",
            "input_tokens": 1800,
            "kiro_simulated_cache_enabled": true,
            "cache_creation_input_tokens": 1200,
            "cache_read_input_tokens": 300,
        })),
        status_code: 200,
        headers: BTreeMap::new(),
        body_json: Some(json!({"id": "kiro-sync-response-1"})),
        client_body_json: None,
        body_base64: None,
        telemetry: None,
    };

    let event = build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.event_type, UsageEventType::Completed);
    assert_eq!(event.data.input_tokens, Some(300));
    assert_eq!(event.data.cache_creation_input_tokens, Some(1200));
    assert_eq!(event.data.cache_read_input_tokens, Some(300));
    assert_eq!(event.data.total_tokens, Some(300));
    assert_eq!(
        event.data.request_metadata.as_ref().unwrap()["analytics_measurement"]["source"],
        "estimated"
    );

    let mut payload = payload;
    payload.body_json = Some(json!({"usage": {"output_tokens": 17}}));
    let mixed =
        build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload).unwrap();
    assert_eq!(mixed.data.output_tokens, Some(17));
    assert_eq!(mixed.data.cache_read_input_tokens, Some(300));
    assert_eq!(
        mixed.data.request_metadata.as_ref().unwrap()["analytics_measurement"]["source"],
        "mixed"
    );

    payload.report_context.as_mut().unwrap()["usage_token_source"] = json!("estimated");
    let native =
        build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload).unwrap();
    assert_eq!(native.data.output_tokens, Some(17));
    assert_eq!(
        native.data.request_metadata.as_ref().unwrap()["analytics_measurement"]["source"],
        "estimated"
    );
}

#[test]
fn sync_terminal_usage_treats_null_error_field_as_success() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-sync-null-error-1".to_string(),
        candidate_id: Some("cand-sync-null-error-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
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
        trace_id: "trace-sync-null-error-1".to_string(),
        report_kind: "claude_cli_sync_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "claude:messages",
            "provider_api_format": "openai:responses",
            "needs_conversion": true,
        })),
        status_code: 200,
        headers: BTreeMap::new(),
        body_json: Some(json!({
            "id": "resp_1",
            "status": "completed",
            "error": null,
            "usage": {
                "input_tokens": 24,
                "output_tokens": 11,
                "total_tokens": 35
            }
        })),
        client_body_json: Some(json!({
            "type": "message",
            "usage": {
                "input_tokens": 24,
                "output_tokens": 11
            }
        })),
        body_base64: None,
        telemetry: None,
    };

    let event = build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.event_type, UsageEventType::Completed);
    assert_eq!(event.data.status_code, Some(200));
    assert_eq!(event.data.input_tokens, Some(24));
    assert_eq!(event.data.output_tokens, Some(11));
}

#[test]
fn manual_terminal_seed_event_builder_sanitizes_metadata_but_preserves_headers_and_bodies() {
    let event = build_terminal_usage_event_from_seed(TerminalUsageSeed {
        token_measurement_source: "reported",
        terminal_state: UsageTerminalState::Completed,
        client_contract: "openai:chat".to_string(),
        provider_contract: "openai:chat".to_string(),
        request_id: "req-manual-seed-1".to_string(),
        user_id: Some("user-1".to_string()),
        api_key_id: Some("key-1".to_string()),
        username: Some("alice".to_string()),
        api_key_name: Some("primary".to_string()),
        provider_name: "OpenAI".to_string(),
        model: "gpt-5".to_string(),
        target_model: None,
        model_id: None,
        global_model_id: None,
        provider_id: Some("provider-1".to_string()),
        provider_endpoint_id: Some("endpoint-1".to_string()),
        provider_api_key_id: Some("upstream-key-1".to_string()),
        request_type: "chat".to_string(),
        has_format_conversion: false,
        is_stream: false,
        body_refs: UsageBodyRefsSeed::default(),
        body_states: UsageBodyStatesSeed::default(),
        routing: UsageRoutingSeed {
            candidate_id: Some("cand-1".to_string()),
            ..UsageRoutingSeed::default()
        },
        status_code: 200,
        terminal_error_message: None,
        terminal_failure_category: None,
        response_time_ms: Some(123),
        first_byte_time_ms: Some(45),
        request_headers: Some(json!({
            "authorization": "Bearer very-secret-token",
            "accept": "application/json"
        })),
        request_body: Some(json!({
            "payload": "x".repeat(MAX_USAGE_CAPTURE_BYTES + 1)
        })),
        provider_request_headers: Some(json!({
            "x-api-key": "sk-proj-super-secret"
        })),
        provider_request: None,
        provider_response_headers: Some(json!({
            "set-cookie": "session=extremely-secret-cookie"
        })),
        provider_response: Some(json!({
            "usage": {
                "input_tokens": 1,
                "output_tokens": 2,
                "total_tokens": 3
            }
        })),
        client_response_headers: Some(json!({
            "authorization": "Bearer client-secret"
        })),
        client_response: None,
        request_metadata: Some(json!({
            "candidate_id": "cand-1",
            "billing_snapshot": {
                "payload": "x".repeat(32 * 1024)
            }
        })),
        audit_payload: None,
        standardized_usage: None,
    })
    .expect("usage event should build");

    assert_eq!(
        event.data.request_headers,
        Some(json!({
            "authorization": "Bearer very-secret-token",
            "accept": "application/json"
        }))
    );
    assert_eq!(
        event.data.provider_request_headers,
        Some(json!({
            "x-api-key": "sk-proj-super-secret"
        }))
    );
    assert_eq!(
        event.data.response_headers,
        Some(json!({
            "set-cookie": "session=extremely-secret-cookie"
        }))
    );
    assert_eq!(
        event.data.client_response_headers,
        Some(json!({
            "authorization": "Bearer client-secret"
        }))
    );
    assert_eq!(
        event.data.request_body,
        Some(json!({
            "payload": "x".repeat(MAX_USAGE_CAPTURE_BYTES + 1)
        }))
    );
    assert_eq!(event.data.input_tokens, Some(1));
    assert_eq!(event.data.output_tokens, Some(2));
    assert_eq!(event.data.total_tokens, Some(3));
    assert_eq!(event.data.candidate_id.as_deref(), Some("cand-1"));
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|value| value.get("candidate_id")),
        None
    );
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|value| value.get("billing_snapshot")),
        None
    );
}
