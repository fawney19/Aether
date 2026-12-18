use super::*;
use base64::Engine as _;

#[test]
fn builds_stream_terminal_usage_from_provider_body_and_preserves_client_body() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-usage-1".to_string(),
        candidate_id: Some("cand-stream-usage-1".to_string()),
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
    let payload = GatewayStreamReportRequest {
        trace_id: "trace-stream-usage-1".to_string(),
        report_kind: "openai_chat_stream_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:chat",
            "provider_api_format": "openai:responses",
            "needs_conversion": true
        })),
        status_code: 200,
        headers: BTreeMap::new(),
        provider_body_base64: Some(
            base64::engine::general_purpose::STANDARD.encode(
                serde_json::to_vec(&json!({
                    "usage": {
                        "prompt_tokens": 3,
                        "completion_tokens": 5,
                        "total_tokens": 8
                    }
                }))
                .expect("provider body should encode"),
            ),
        ),
        provider_body_state: Some(UsageBodyCaptureState::Inline),
        client_body_base64: Some(
            base64::engine::general_purpose::STANDARD
                .encode("data: {\"id\":\"chatcmpl_123\"}\n\ndata: [DONE]\n"),
        ),
        client_body_state: Some(UsageBodyCaptureState::Inline),
        terminal_summary: None,
        telemetry: None,
    };

    let event = build_stream_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.data.input_tokens, Some(3));
    assert_eq!(event.data.output_tokens, Some(5));
    assert_eq!(event.data.total_tokens, Some(8));
    assert_eq!(
        event.data.response_body,
        Some(json!({
            "usage": {
                "prompt_tokens": 3,
                "completion_tokens": 5,
                "total_tokens": 8
            }
        }))
    );
    assert_eq!(
        event.data.client_response_body,
        Some(json!({
            "chunks": [
                {
                    "id": "chatcmpl_123"
                }
            ],
            "metadata": {
                "stream": true,
                "total_chunks": 1,
                "stored_chunks": 1,
                "content_length": 42,
                "has_completion": true
            }
        }))
    );
}

#[test]
fn cancelled_stream_usage_does_not_estimate_tokens_from_request_or_partial_response() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-cancelled-estimated-usage-1".to_string(),
        candidate_id: Some("cand-stream-cancelled-estimated-usage-1".to_string()),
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
            "input": "Write a short greeting for a usage test",
            "stream": true
        })),
        stream: true,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.4".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let sse_body = concat!(
        "event: response.created\n",
        "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_cancel_123\",\"model\":\"gpt-5.4\"}}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hello there friend\"}\n\n"
    );
    let payload = GatewayStreamReportRequest {
        trace_id: "trace-stream-cancelled-estimated-usage-1".to_string(),
        report_kind: "openai_responses_stream_cancelled".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:responses",
            "provider_api_format": "openai:responses",
            "provider_request_body": {
                "model": "gpt-5.4",
                "input": "Write a short greeting for a usage test",
                "stream": true
            }
        })),
        status_code: 499,
        headers: BTreeMap::new(),
        provider_body_base64: Some(base64::engine::general_purpose::STANDARD.encode(sse_body)),
        provider_body_state: Some(UsageBodyCaptureState::Inline),
        client_body_base64: None,
        client_body_state: Some(UsageBodyCaptureState::None),
        terminal_summary: None,
        telemetry: None,
    };

    let event = build_stream_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.event_type, UsageEventType::Cancelled);
    assert_eq!(event.data.input_tokens, None);
    assert_eq!(event.data.output_tokens, None);
    assert_eq!(event.data.total_tokens, None);
    assert_eq!(event.data.cache_read_input_tokens, None);
}

#[test]
fn cancelled_stream_usage_does_not_infer_cache_or_token_estimates_from_prompt_cache_key() {
    let request_body = json!({
        "model": "gpt-5.4",
        "input": "Use the cached project context and answer briefly",
        "prompt_cache_key": "prompt-session-1",
        "stream": true
    });
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-cancelled-cache-estimated-usage-1".to_string(),
        candidate_id: Some("cand-stream-cancelled-cache-estimated-usage-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(request_body.clone()),
        stream: true,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.4".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let payload = GatewayStreamReportRequest {
        trace_id: "trace-stream-cancelled-cache-estimated-usage-1".to_string(),
        report_kind: "openai_responses_stream_cancelled".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:responses",
            "provider_api_format": "openai:responses",
            "provider_request_body": request_body
        })),
        status_code: 499,
        headers: BTreeMap::new(),
        provider_body_base64: Some(base64::engine::general_purpose::STANDARD.encode(
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"cached answer\"}\n\n",
        )),
        provider_body_state: Some(UsageBodyCaptureState::Inline),
        client_body_base64: None,
        client_body_state: Some(UsageBodyCaptureState::None),
        terminal_summary: None,
        telemetry: None,
    };

    let event = build_stream_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.event_type, UsageEventType::Cancelled);
    assert_eq!(event.data.input_tokens, None);
    assert_eq!(event.data.output_tokens, None);
    assert_eq!(event.data.total_tokens, None);
    assert_eq!(event.data.cache_read_input_tokens, None);
}

#[test]
fn cancelled_stream_usage_preserves_terminal_summary_usage() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-cancelled-summary-usage-1".to_string(),
        candidate_id: Some("cand-stream-cancelled-summary-usage-1".to_string()),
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
            "input": "This cancelled request has terminal upstream usage",
            "stream": true
        })),
        stream: true,
        client_api_format: "openai:responses".to_string(),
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
        trace_id: "trace-stream-cancelled-summary-usage-1".to_string(),
        report_kind: "openai_responses_stream_cancelled".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:responses",
            "provider_api_format": "openai:responses"
        })),
        status_code: 499,
        headers: BTreeMap::new(),
        provider_body_base64: None,
        provider_body_state: Some(UsageBodyCaptureState::None),
        client_body_base64: None,
        client_body_state: Some(UsageBodyCaptureState::None),
        terminal_summary: Some(ExecutionStreamTerminalSummary {
            standardized_usage: Some(standardized_usage),
            finish_reason: None,
            response_id: Some("resp_cancel_summary_1".to_string()),
            model: Some("gpt-5.4".to_string()),
            provider_actual_service_tier: None,
            observed_finish: true,
            unknown_event_count: 0,
            ..ExecutionStreamTerminalSummary::default()
        }),
        telemetry: None,
    };

    let event = build_stream_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.event_type, UsageEventType::Cancelled);
    assert_eq!(event.data.input_tokens, Some(13));
    assert_eq!(event.data.output_tokens, Some(21));
    assert_eq!(event.data.total_tokens, Some(34));
    assert_eq!(event.data.cache_creation_input_tokens, Some(2));
    assert_eq!(event.data.cache_read_input_tokens, Some(3));
}

#[test]
fn failed_stream_usage_does_not_estimate_partial_response_tokens() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-failed-estimated-usage-1".to_string(),
        candidate_id: Some("cand-stream-failed-estimated-usage-1".to_string()),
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
            "input": "This failed request should not be billed",
            "stream": true
        })),
        stream: true,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.4".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let payload = GatewayStreamReportRequest {
        trace_id: "trace-stream-failed-estimated-usage-1".to_string(),
        report_kind: "openai_responses_stream_failed".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:responses",
            "provider_api_format": "openai:responses",
            "provider_request_body": {
                "model": "gpt-5.4",
                "input": "This failed request should not be billed",
                "stream": true
            }
        })),
        status_code: 500,
        headers: BTreeMap::new(),
        provider_body_base64: Some(base64::engine::general_purpose::STANDARD.encode(
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"partial text\"}\n\n",
        )),
        provider_body_state: Some(UsageBodyCaptureState::Inline),
        client_body_base64: None,
        client_body_state: Some(UsageBodyCaptureState::None),
        terminal_summary: None,
        telemetry: None,
    };

    let event = build_stream_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.event_type, UsageEventType::Failed);
    assert_eq!(event.data.input_tokens, None);
    assert_eq!(event.data.output_tokens, None);
    assert_eq!(event.data.total_tokens, None);
}

#[test]
fn stream_terminal_usage_marks_redirect_status_as_failed() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-redirect-usage".to_string(),
        candidate_id: Some("cand-stream-redirect-usage".to_string()),
        provider_name: Some("ChatGPTWeb".to_string()),
        provider_id: "provider-redirect".to_string(),
        endpoint_id: "endpoint-redirect".to_string(),
        key_id: "key-redirect".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1beta/models/gemini:streamGenerateContent".to_string(),
        headers: BTreeMap::new(),
        content_type: None,
        content_encoding: None,
        body: RequestBody {
            json_body: None,
            body_bytes_b64: None,
            body_ref: None,
        },
        stream: true,
        client_api_format: "gemini:generate_content".to_string(),
        provider_api_format: "gemini:generate_content".to_string(),
        model_name: Some("gemini".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let client_body = json!({
        "error": {
            "type": "execution_runtime_non_success_status",
            "message": "execution runtime stream returned non-success status 302",
            "code": 302,
            "upstream_status": 302,
            "location": "/"
        }
    });
    let payload = GatewayStreamReportRequest {
        trace_id: "trace-stream-redirect-usage".to_string(),
        report_kind: "gemini_chat_stream_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "gemini:generate_content",
            "provider_api_format": "gemini:generate_content"
        })),
        status_code: 302,
        headers: BTreeMap::from([
            ("content-type".to_string(), "application/json".to_string()),
            ("x-aether-upstream-status".to_string(), "302".to_string()),
        ]),
        provider_body_base64: Some(
            base64::engine::general_purpose::STANDARD
                .encode(br#"{"error":{"message":"raw redirect body"}}"#),
        ),
        provider_body_state: Some(UsageBodyCaptureState::Inline),
        client_body_base64: Some(
            base64::engine::general_purpose::STANDARD
                .encode(serde_json::to_vec(&client_body).expect("body should encode")),
        ),
        client_body_state: Some(UsageBodyCaptureState::Inline),
        terminal_summary: None,
        telemetry: None,
    };

    let event = build_stream_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.event_type, UsageEventType::Failed);
    assert_eq!(event.data.status_code, Some(302));
    assert_eq!(event.data.error_category.as_deref(), Some("redirect"));
    assert_eq!(
        event.data.error_message.as_deref(),
        Some("raw redirect body")
    );
}
