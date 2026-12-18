use super::*;

#[test]
fn completed_image_usage_estimates_request_tokens_when_provider_usage_is_missing() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-image-completed-estimate-1".to_string(),
        candidate_id: Some("cand-image-completed-estimate-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/images/generations".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "gpt-image-2",
            "prompt": "draw a small red cube on a clean desk",
            "size": "1024x1024",
            "quality": "medium"
        })),
        stream: true,
        client_api_format: "openai:chat".to_string(),
        provider_api_format: "openai:image".to_string(),
        model_name: Some("gpt-image-2".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let mut standardized_usage = StandardizedUsage::new();
    standardized_usage.request_count = 1;
    standardized_usage
        .dimensions
        .insert("image_count".to_string(), json!(1));
    standardized_usage
        .dimensions
        .insert("image_size".to_string(), json!("1024x1024"));
    standardized_usage
        .dimensions
        .insert("image_quality".to_string(), json!("medium"));
    let payload = GatewayStreamReportRequest {
        trace_id: "trace-image-completed-estimate-1".to_string(),
        report_kind: "openai_chat_stream_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:chat",
            "provider_api_format": "openai:image",
            "image_request": {
                "size": "1024x1024",
                "quality": "medium"
            }
        })),
        status_code: 200,
        headers: BTreeMap::new(),
        provider_body_base64: None,
        provider_body_state: Some(UsageBodyCaptureState::None),
        client_body_base64: None,
        client_body_state: Some(UsageBodyCaptureState::None),
        terminal_summary: Some(ExecutionStreamTerminalSummary {
            standardized_usage: Some(standardized_usage),
            finish_reason: Some("stop".to_string()),
            response_id: Some("resp_image_estimate_1".to_string()),
            model: Some("gpt-image-2".to_string()),
            provider_actual_service_tier: None,
            observed_finish: true,
            unknown_event_count: 0,
            ..ExecutionStreamTerminalSummary::default()
        }),
        telemetry: None,
    };

    let event = build_stream_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.event_type, UsageEventType::Completed);
    assert!(event.data.input_tokens.unwrap_or_default() > 0);
    assert_eq!(event.data.output_tokens.unwrap_or_default(), 0);
    assert_eq!(event.data.total_tokens, event.data.input_tokens);
    assert_eq!(
        event.data.request_metadata.as_ref().unwrap()["analytics_measurement"]["source"],
        "estimated"
    );
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|metadata| metadata.get("dimensions"))
            .and_then(|dimensions| dimensions.get("image_count"))
            .and_then(Value::as_i64),
        Some(1)
    );
}

#[test]
fn sync_completed_openai_image_usage_infers_image_dimensions_from_response() {
    let request_body = json!({
        "model": "gpt-image-2",
        "prompt": "draw a small red cube on a clean desk",
        "size": "1024x1024",
        "quality": "medium",
        "output_format": "png"
    });
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-image-sync-completed-dimensions-1".to_string(),
        candidate_id: Some("cand-image-sync-completed-dimensions-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/images/generations".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(request_body.clone()),
        stream: false,
        client_api_format: "openai:image".to_string(),
        provider_api_format: "openai:image".to_string(),
        model_name: Some("gpt-image-2".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let payload = GatewaySyncReportRequest {
        trace_id: "trace-image-sync-completed-dimensions-1".to_string(),
        report_kind: "openai_image_sync_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:image",
            "provider_api_format": "openai:image",
            "provider_request_body": request_body
        })),
        status_code: 200,
        headers: BTreeMap::new(),
        body_json: Some(json!({
            "created": 1_700_000_000,
            "data": [{ "b64_json": "abc" }]
        })),
        client_body_json: None,
        body_base64: None,
        telemetry: None,
    };

    let event = build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    let dimensions = event
        .data
        .request_metadata
        .as_ref()
        .and_then(|metadata| metadata.get("dimensions"))
        .expect("dimensions should exist");
    assert_eq!(event.event_type, UsageEventType::Completed);
    assert!(event.data.input_tokens.unwrap_or_default() > 0);
    assert_eq!(dimensions.get("image_count"), Some(&json!(1)));
    assert_eq!(dimensions.get("image_size"), Some(&json!("1024x1024")));
    assert_eq!(dimensions.get("image_quality"), Some(&json!("medium")));
    assert_eq!(dimensions.get("image_output_format"), Some(&json!("png")));
}

#[test]
fn sync_completed_openai_image_usage_preserves_native_usage_with_image_count() {
    let request_body = json!({
        "model": "gpt-image-2",
        "prompt": "draw a small red cube on a clean desk",
        "size": "1024x1024",
        "quality": "medium"
    });
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-image-sync-native-usage-1".to_string(),
        candidate_id: Some("cand-image-sync-native-usage-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/images/generations".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(request_body.clone()),
        stream: false,
        client_api_format: "openai:image".to_string(),
        provider_api_format: "openai:image".to_string(),
        model_name: Some("gpt-image-2".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let payload = GatewaySyncReportRequest {
        trace_id: "trace-image-sync-native-usage-1".to_string(),
        report_kind: "openai_image_sync_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:image",
            "provider_api_format": "openai:image",
            "provider_request_body": request_body
        })),
        status_code: 200,
        headers: BTreeMap::new(),
        body_json: Some(json!({
            "usage": {
                "input_tokens": 11,
                "output_tokens": 22,
                "total_tokens": 33
            },
            "data": [{ "b64_json": "abc" }]
        })),
        client_body_json: None,
        body_base64: None,
        telemetry: None,
    };

    let event = build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.event_type, UsageEventType::Completed);
    assert_eq!(event.data.input_tokens, Some(11));
    assert_eq!(event.data.output_tokens, Some(22));
    assert_eq!(event.data.total_tokens, Some(33));
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|metadata| metadata.get("dimensions"))
            .and_then(|dimensions| dimensions.get("image_count")),
        Some(&json!(1))
    );
}
