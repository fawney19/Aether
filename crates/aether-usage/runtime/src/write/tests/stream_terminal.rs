use super::*;
use base64::Engine as _;

#[test]
fn builds_stream_terminal_usage_from_terminal_summary_usage_without_decoding_bodies() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-summary-usage-1".to_string(),
        candidate_id: Some("cand-stream-summary-usage-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: None,
        content_encoding: None,
        body: RequestBody {
            json_body: None,
            body_bytes_b64: None,
            body_ref: None,
        },
        stream: true,
        client_api_format: "openai:chat".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.4".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let mut standardized_usage = StandardizedUsage::new();
    standardized_usage.input_tokens = 13;
    standardized_usage.output_tokens = 21;
    standardized_usage.cache_creation_tokens = 2;
    standardized_usage.cache_read_tokens = 3;
    let payload = GatewayStreamReportRequest {
        trace_id: "trace-stream-summary-usage-1".to_string(),
        report_kind: "openai_chat_stream_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:chat",
            "provider_api_format": "openai:responses",
            "needs_conversion": true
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
            response_id: Some("resp_summary_1".to_string()),
            model: Some("gpt-5.4".to_string()),
            provider_actual_service_tier: Some("Default".to_string()),
            observed_finish: true,
            unknown_event_count: 0,
            ..ExecutionStreamTerminalSummary::default()
        }),
        telemetry: None,
    };

    let event = build_stream_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.data.input_tokens, Some(13));
    assert_eq!(event.data.output_tokens, Some(21));
    assert_eq!(event.data.total_tokens, Some(34));
    assert_eq!(event.data.cache_creation_input_tokens, Some(2));
    assert_eq!(event.data.cache_read_input_tokens, Some(3));
    assert!(event.data.response_body.is_none());
    assert!(event.data.client_response_body.is_none());
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|metadata| metadata.get("provider_actual_service_tier"))
            .and_then(Value::as_str),
        Some("default")
    );
}

#[test]
fn stream_terminal_usage_marks_missing_observed_finish_as_failed() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-missing-finish-1".to_string(),
        candidate_id: Some("cand-stream-missing-finish-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: None,
        content_encoding: None,
        body: RequestBody {
            json_body: None,
            body_bytes_b64: None,
            body_ref: None,
        },
        stream: true,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let payload = GatewayStreamReportRequest {
        trace_id: "trace-stream-missing-finish-1".to_string(),
        report_kind: "openai_responses_stream_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:responses",
            "provider_api_format": "openai:responses"
        })),
        status_code: 200,
        headers: BTreeMap::new(),
        provider_body_base64: None,
        provider_body_state: Some(UsageBodyCaptureState::None),
        client_body_base64: None,
        client_body_state: Some(UsageBodyCaptureState::None),
        terminal_summary: Some(ExecutionStreamTerminalSummary {
            response_id: Some("resp_missing_finish".to_string()),
            model: Some("gpt-5.5".to_string()),
            observed_finish: false,
            ..ExecutionStreamTerminalSummary::default()
        }),
        telemetry: None,
    };

    let event = build_stream_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.event_type, UsageEventType::Failed);
    assert_eq!(event.data.status_code, Some(200));
    assert_eq!(
        event.data.error_category.as_deref(),
        Some("stream_missing_terminal_event")
    );
    assert_eq!(
        event.data.error_message.as_deref(),
        Some("execution runtime stream ended before provider terminal event")
    );
    assert_eq!(event.data.input_tokens, None);
    assert_eq!(event.data.output_tokens, None);
}

#[test]
fn stream_terminal_usage_marks_empty_openai_responses_capture_as_missing_terminal() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-empty-capture-1".to_string(),
        candidate_id: Some("cand-stream-empty-capture-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: None,
        content_encoding: None,
        body: RequestBody {
            json_body: None,
            body_bytes_b64: None,
            body_ref: None,
        },
        stream: true,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let payload = GatewayStreamReportRequest {
        trace_id: "trace-stream-empty-capture-1".to_string(),
        report_kind: "openai_responses_stream_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:responses",
            "provider_api_format": "openai:responses"
        })),
        status_code: 200,
        headers: BTreeMap::new(),
        provider_body_base64: None,
        provider_body_state: Some(UsageBodyCaptureState::None),
        client_body_base64: None,
        client_body_state: Some(UsageBodyCaptureState::None),
        terminal_summary: None,
        telemetry: None,
    };

    let event = build_stream_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.event_type, UsageEventType::Failed);
    assert_eq!(event.data.status_code, Some(200));
    assert_eq!(
        event.data.error_category.as_deref(),
        Some("stream_missing_terminal_event")
    );
    assert_eq!(
        event.data.error_message.as_deref(),
        Some("execution runtime stream ended before provider terminal event")
    );
    assert_eq!(
        event
            .data
            .client_response_body
            .as_ref()
            .and_then(|body| body.get("error"))
            .and_then(|error| error.get("type"))
            .and_then(Value::as_str),
        Some("stream_missing_terminal_event")
    );
    assert_eq!(
        event.data.client_response_body_state,
        Some(UsageBodyCaptureState::Inline)
    );
}

#[test]
fn stream_terminal_usage_marks_missing_captured_openai_responses_terminal_as_failed() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-missing-captured-finish-1".to_string(),
        candidate_id: Some("cand-stream-missing-captured-finish-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: None,
        content_encoding: None,
        body: RequestBody {
            json_body: None,
            body_bytes_b64: None,
            body_ref: None,
        },
        stream: true,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let provider_sse = concat!(
        "event: response.created\n",
        "data: {\"type\":\"response.created\"}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"hello\"}\n\n"
    );
    let payload = GatewayStreamReportRequest {
        trace_id: "trace-stream-missing-captured-finish-1".to_string(),
        report_kind: "openai_responses_stream_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:responses",
            "provider_api_format": "openai:responses"
        })),
        status_code: 200,
        headers: BTreeMap::from([("content-type".to_string(), "text/event-stream".to_string())]),
        provider_body_base64: Some(
            base64::engine::general_purpose::STANDARD.encode(provider_sse.as_bytes()),
        ),
        provider_body_state: Some(UsageBodyCaptureState::Inline),
        client_body_base64: None,
        client_body_state: Some(UsageBodyCaptureState::None),
        terminal_summary: None,
        telemetry: None,
    };

    let event = build_stream_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.event_type, UsageEventType::Failed);
    assert_eq!(event.data.status_code, Some(200));
    assert_eq!(
        event.data.error_category.as_deref(),
        Some("stream_missing_terminal_event")
    );
    assert_eq!(
        event.data.error_message.as_deref(),
        Some("execution runtime stream ended before provider terminal event")
    );
}

#[test]
fn stream_terminal_usage_ignores_missing_terminal_from_truncated_capture() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-truncated-captured-finish-1".to_string(),
        candidate_id: Some("cand-stream-truncated-captured-finish-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: None,
        content_encoding: None,
        body: RequestBody {
            json_body: None,
            body_bytes_b64: None,
            body_ref: None,
        },
        stream: true,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let provider_sse = concat!(
        "event: response.created\n",
        "data: {\"type\":\"response.created\"}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"hello\"}\n\n"
    );
    let payload = GatewayStreamReportRequest {
        trace_id: "trace-stream-truncated-captured-finish-1".to_string(),
        report_kind: "openai_responses_stream_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:responses",
            "provider_api_format": "openai:responses"
        })),
        status_code: 200,
        headers: BTreeMap::from([("content-type".to_string(), "text/event-stream".to_string())]),
        provider_body_base64: Some(
            base64::engine::general_purpose::STANDARD.encode(provider_sse.as_bytes()),
        ),
        provider_body_state: Some(UsageBodyCaptureState::Truncated),
        client_body_base64: None,
        client_body_state: Some(UsageBodyCaptureState::None),
        terminal_summary: None,
        telemetry: None,
    };

    let event = build_stream_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.event_type, UsageEventType::Completed);
    assert_eq!(event.data.status_code, Some(200));
    assert_eq!(event.data.error_category, None);
    assert_eq!(event.data.error_message, None);
}

#[test]
fn stream_terminal_usage_marks_http_200_response_failed_as_stream_terminal_error() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-response-failed-1".to_string(),
        candidate_id: Some("cand-stream-response-failed-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: None,
        content_encoding: None,
        body: RequestBody {
            json_body: None,
            body_bytes_b64: None,
            body_ref: None,
        },
        stream: true,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let message = "This content was flagged for possible cybersecurity risk";
    let provider_sse = format!(
        concat!(
            "event: response.failed\n",
            "data: {{\"type\":\"response.failed\",\"response\":{{\"status\":\"failed\",\"error\":{{\"message\":\"{}\",\"code\":\"cyber_policy\"}}}}}}\n\n"
        ),
        message
    );
    let payload = GatewayStreamReportRequest {
        trace_id: "trace-stream-response-failed-1".to_string(),
        report_kind: "openai_responses_stream_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:responses",
            "provider_api_format": "openai:responses"
        })),
        status_code: 200,
        headers: BTreeMap::from([("content-type".to_string(), "text/event-stream".to_string())]),
        provider_body_base64: Some(base64::engine::general_purpose::STANDARD.encode(provider_sse)),
        provider_body_state: Some(UsageBodyCaptureState::Inline),
        client_body_base64: None,
        client_body_state: Some(UsageBodyCaptureState::None),
        terminal_summary: Some(ExecutionStreamTerminalSummary {
            response_id: Some("resp_failed".to_string()),
            model: Some("gpt-5.5".to_string()),
            observed_finish: true,
            parser_error: Some(message.to_string()),
            ..ExecutionStreamTerminalSummary::default()
        }),
        telemetry: None,
    };

    let event = build_stream_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.event_type, UsageEventType::Failed);
    assert_eq!(event.data.status_code, Some(200));
    assert_eq!(event.data.error_message.as_deref(), Some(message));
    assert_eq!(
        event.data.error_category.as_deref(),
        Some("stream_terminal_error")
    );
    assert_eq!(
        event
            .data
            .client_response_body
            .as_ref()
            .and_then(|body| body.get("error"))
            .and_then(|error| error.get("code"))
            .and_then(Value::as_str),
        Some("cyber_policy")
    );
    assert_eq!(
        event
            .data
            .client_response_body
            .as_ref()
            .and_then(|body| body.get("error"))
            .and_then(|error| error.get("type"))
            .and_then(Value::as_str),
        Some("stream_terminal_error")
    );
}
