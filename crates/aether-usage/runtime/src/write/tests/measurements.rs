use super::*;
use base64::Engine as _;

#[test]
fn stream_terminal_usage_prefers_more_complete_provider_chunks_usage() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-provider-chunks-usage-1".to_string(),
        candidate_id: Some("cand-stream-provider-chunks-usage-1".to_string()),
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
    let mut partial_summary_usage = StandardizedUsage::new();
    partial_summary_usage.output_tokens = 148;
    let provider_body = json!({
        "chunks": [
            {
                "type": "response.created",
                "response": {
                    "id": "resp_123",
                    "object": "response",
                    "model": "gpt-5.5",
                    "status": "in_progress",
                    "usage": null
                }
            },
            {
                "type": "response.completed",
                "response": {
                    "id": "resp_123",
                    "object": "response",
                    "model": "gpt-5.5",
                    "status": "completed",
                    "usage": {
                        "input_tokens": 26,
                        "input_tokens_details": {
                            "cached_tokens": 0
                        },
                        "output_tokens": 148,
                        "output_tokens_details": {
                            "reasoning_tokens": 10
                        },
                        "total_tokens": 174
                    }
                },
                "sequence_number": 141
            }
        ],
        "metadata": {
            "stream": true,
            "total_chunks": 142,
            "stored_chunks": 142
        }
    });
    let payload = GatewayStreamReportRequest {
        trace_id: "trace-stream-provider-chunks-usage-1".to_string(),
        report_kind: "openai_responses_stream_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:responses",
            "provider_api_format": "openai:responses",
        })),
        status_code: 200,
        headers: BTreeMap::new(),
        provider_body_base64: Some(
            base64::engine::general_purpose::STANDARD.encode(provider_body.to_string()),
        ),
        provider_body_state: Some(UsageBodyCaptureState::Inline),
        client_body_base64: None,
        client_body_state: Some(UsageBodyCaptureState::None),
        terminal_summary: Some(ExecutionStreamTerminalSummary {
            standardized_usage: Some(partial_summary_usage),
            finish_reason: None,
            response_id: Some("resp_123".to_string()),
            model: Some("gpt-5.5".to_string()),
            provider_actual_service_tier: None,
            observed_finish: true,
            unknown_event_count: 0,
            ..ExecutionStreamTerminalSummary::default()
        }),
        telemetry: None,
    };

    let event = build_stream_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.data.input_tokens, Some(26));
    assert_eq!(event.data.output_tokens, Some(148));
    assert_eq!(event.data.total_tokens, Some(174));
    assert_eq!(event.data.cache_read_input_tokens, None);
}

#[test]
fn builds_stream_terminal_usage_from_sse_chunks_and_extracts_usage() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-usage-2".to_string(),
        candidate_id: Some("cand-stream-usage-2".to_string()),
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
        model_name: Some("gpt-5.4".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let sse_body = concat!(
        "event: response.created\n",
        "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_123\",\"object\":\"response\",\"model\":\"gpt-5.4\",\"status\":\"in_progress\"}}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hello from Responses stream\"}\n\n",
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_123\",\"object\":\"response\",\"model\":\"gpt-5.4\",\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Hello from Responses stream\"}]}],\"usage\":{\"input_tokens\":3,\"input_tokens_details\":{\"cached_tokens\":2,\"cached_creation_tokens\":1},\"output_tokens\":5,\"output_tokens_details\":{\"reasoning_tokens\":1},\"total_tokens\":8}}}\n\n",
        "data: [DONE]\n",
    );
    let payload = GatewayStreamReportRequest {
        trace_id: "trace-stream-usage-2".to_string(),
        report_kind: "openai_responses_stream_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:responses",
            "provider_api_format": "openai:responses",
        })),
        status_code: 200,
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

    assert_eq!(event.data.input_tokens, Some(3));
    assert_eq!(event.data.output_tokens, Some(5));
    assert_eq!(event.data.total_tokens, Some(8));
    assert_eq!(event.data.cache_creation_input_tokens, Some(1));
    assert_eq!(event.data.cache_read_input_tokens, Some(2));
    assert_eq!(
        event.data.response_body,
        Some(json!({
            "chunks": [
                {
                    "type": "response.created",
                    "response": {
                        "id": "resp_123",
                        "object": "response",
                        "model": "gpt-5.4",
                        "status": "in_progress"
                    }
                },
                {
                    "type": "response.output_text.delta",
                    "delta": "Hello from Responses stream"
                },
                {
                    "type": "response.completed",
                    "response": {
                        "id": "resp_123",
                        "object": "response",
                        "model": "gpt-5.4",
                        "status": "completed",
                        "output": [
                            {
                                "type": "message",
                                "role": "assistant",
                                "content": [
                                    {
                                        "type": "output_text",
                                        "text": "Hello from Responses stream"
                                    }
                                ]
                            }
                        ],
                        "usage": {
                            "input_tokens": 3,
                            "input_tokens_details": {
                                "cached_tokens": 2,
                                "cached_creation_tokens": 1
                            },
                            "output_tokens": 5,
                            "output_tokens_details": {
                                "reasoning_tokens": 1
                            },
                            "total_tokens": 8
                        }
                    }
                }
            ],
            "metadata": {
                "stream": true,
                "total_chunks": 3,
                "stored_chunks": 3,
                "content_length": sse_body.len(),
                "has_completion": true
            }
        }))
    );
}

#[test]
fn builds_sync_terminal_usage_from_provider_body_and_preserves_client_body() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-sync-usage-1".to_string(),
        candidate_id: Some("cand-sync-usage-1".to_string()),
        provider_name: Some("Gemini".to_string()),
        provider_id: "provider-2".to_string(),
        endpoint_id: "endpoint-2".to_string(),
        key_id: "key-2".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1beta/models/gemini:generateContent".to_string(),
        headers: BTreeMap::new(),
        content_type: None,
        content_encoding: None,
        body: RequestBody {
            json_body: None,
            body_bytes_b64: None,
            body_ref: None,
        },
        stream: false,
        client_api_format: "openai:chat".to_string(),
        provider_api_format: "gemini:generate_content".to_string(),
        model_name: Some("gpt-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let payload = GatewaySyncReportRequest {
        trace_id: "trace-sync-usage-1".to_string(),
        report_kind: "openai_chat_sync_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:chat",
            "provider_api_format": "gemini:generate_content",
            "needs_conversion": true
        })),
        status_code: 200,
        headers: BTreeMap::from([
            (
                "authorization".to_string(),
                "Bearer very-secret-token".to_string(),
            ),
            ("content-type".to_string(), "application/json".to_string()),
        ]),
        body_json: Some(json!({
            "usageMetadata": {
                "promptTokenCount": 4,
                "candidatesTokenCount": 6,
                "totalTokenCount": 10
            }
        })),
        client_body_json: Some(json!({
            "id": "chatcmpl_456",
            "object": "chat.completion"
        })),
        body_base64: None,
        telemetry: None,
    };

    let event = build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.data.input_tokens, Some(4));
    assert_eq!(event.data.output_tokens, Some(6));
    assert_eq!(event.data.total_tokens, Some(10));
    assert_eq!(
        event.data.request_metadata.as_ref().unwrap()["analytics_measurement"]["source"],
        "reported"
    );
    for source in ["estimated", "mixed"] {
        let mut payload = payload.clone();
        payload.report_context.as_mut().unwrap()["usage_token_source"] = json!(source);
        let event =
            build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
                .unwrap();
        assert_eq!(event.data.input_tokens, Some(4));
        assert_eq!(event.data.output_tokens, Some(6));
        assert_eq!(event.data.total_tokens, Some(10));
        assert_eq!(
            event.data.request_metadata.as_ref().unwrap()["analytics_measurement"]["source"],
            source
        );
        assert!(event
            .data
            .request_metadata
            .as_ref()
            .unwrap()
            .get("usage_token_source")
            .is_none());

        payload.status_code = 500;
        payload.body_json = Some(json!({"error": {"message": "no token measurement"}}));
        let failed =
            build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
                .unwrap();
        assert!(failed
            .data
            .request_metadata
            .as_ref()
            .unwrap()
            .get("analytics_measurement")
            .is_none());
    }
    assert_eq!(
        event.data.response_headers,
        Some(json!({
            "authorization": "Bearer very-secret-token",
            "content-type": "application/json"
        }))
    );
    assert_eq!(
        event.data.client_response_headers,
        Some(json!({
            "authorization": "Bearer very-secret-token",
            "content-type": "application/json"
        }))
    );
    assert_eq!(
        event.data.response_body,
        Some(json!({
            "usageMetadata": {
                "promptTokenCount": 4,
                "candidatesTokenCount": 6,
                "totalTokenCount": 10
            }
        }))
    );
    assert_eq!(
        event.data.client_response_body,
        Some(json!({
            "id": "chatcmpl_456",
            "object": "chat.completion"
        }))
    );
}

#[test]
fn sync_terminal_usage_prefers_upstream_stream_body_over_aggregated_sync_body() {
    let sse_body = concat!(
        "event: response.created\n",
        "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_sync_stream_123\",\"object\":\"response\",\"model\":\"gpt-5.4\",\"status\":\"in_progress\",\"output\":[]}}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hello from upstream stream\"}\n\n",
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_sync_stream_123\",\"object\":\"response\",\"model\":\"gpt-5.4\",\"status\":\"completed\",\"output\":[],\"usage\":{\"input_tokens\":3,\"output_tokens\":5,\"total_tokens\":8}}}\n\n",
        "data: [DONE]\n",
    );
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-sync-upstream-stream-1".to_string(),
        candidate_id: Some("cand-sync-upstream-stream-1".to_string()),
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
        stream: false,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.4".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let payload = GatewaySyncReportRequest {
        trace_id: "trace-sync-upstream-stream-1".to_string(),
        report_kind: "openai_responses_sync_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:responses",
            "provider_api_format": "openai:responses",
            "upstream_is_stream": true
        })),
        status_code: 200,
        headers: BTreeMap::from([("content-type".to_string(), "text/event-stream".to_string())]),
        body_json: Some(json!({
            "id": "resp_sync_stream_123",
            "object": "response",
            "status": "completed",
            "output": [],
            "usage": {
                "input_tokens": 1,
                "output_tokens": 1,
                "total_tokens": 2
            }
        })),
        client_body_json: Some(json!({
            "id": "resp_sync_stream_123",
            "object": "response",
            "status": "completed",
            "output": [{
                "type": "message",
                "role": "assistant",
                "content": [{
                    "type": "output_text",
                    "text": "Hello from upstream stream"
                }]
            }],
            "usage": {
                "input_tokens": 3,
                "output_tokens": 5,
                "total_tokens": 8
            }
        })),
        body_base64: Some(base64::engine::general_purpose::STANDARD.encode(sse_body)),
        telemetry: None,
    };

    let event = build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.data.input_tokens, Some(3));
    assert_eq!(event.data.output_tokens, Some(5));
    assert_eq!(event.data.total_tokens, Some(8));
    assert_eq!(
        event
            .data
            .response_body
            .as_ref()
            .and_then(|value| value.get("chunks"))
            .and_then(Value::as_array)
            .and_then(|chunks| chunks.get(1))
            .and_then(|chunk| chunk.get("type"))
            .and_then(Value::as_str),
        Some("response.output_text.delta")
    );
    assert_eq!(
        event.data.client_response_body.as_ref().and_then(|value| {
            value
                .get("output")
                .and_then(Value::as_array)
                .and_then(|output| output.first())
                .and_then(|item| item.get("content"))
                .and_then(Value::as_array)
                .and_then(|content| content.first())
                .and_then(|part| part.get("text"))
                .and_then(Value::as_str)
        }),
        Some("Hello from upstream stream")
    );
}
