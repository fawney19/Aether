use super::*;
use base64::Engine as _;

#[test]
fn sync_terminal_usage_prefers_error_body_over_partial_upstream_stream_body() {
    let partial_sse_body = concat!(
        "event: response.created\n",
        "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_partial_123\",\"object\":\"response\",\"model\":\"gpt-5.5\",\"status\":\"in_progress\",\"output\":[]}}\n\n",
        "event: response.output_item.added\n",
        "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"name\":\"exec_command\"}}\n\n",
        "event: response.function_call_arguments.delta\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"delta\":\"{\\\"cmd\\\":\"}\n\n",
    );
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-sync-upstream-stream-error-1".to_string(),
        candidate_id: Some("cand-sync-upstream-stream-error-1".to_string()),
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
        client_api_format: "claude:messages".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let payload = GatewaySyncReportRequest {
        trace_id: "trace-sync-upstream-stream-error-1".to_string(),
        report_kind: "openai_responses_sync_error".to_string(),
        report_context: Some(json!({
            "client_api_format": "claude:messages",
            "provider_api_format": "openai:responses",
            "upstream_is_stream": true,
            "needs_conversion": true
        })),
        status_code: 200,
        headers: BTreeMap::from([("content-type".to_string(), "text/event-stream".to_string())]),
        body_json: Some(json!({
            "error": {
                "type": "internal",
                "message": "error decoding response body: stream error received"
            }
        })),
        client_body_json: None,
        body_base64: Some(base64::engine::general_purpose::STANDARD.encode(partial_sse_body)),
        telemetry: None,
    };

    let event = build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(event.event_type, UsageEventType::Failed);
    assert_eq!(event.data.status_code, Some(200));
    assert_eq!(
        event.data.error_message.as_deref(),
        Some("error decoding response body: stream error received")
    );
    assert_eq!(
        event
            .data
            .response_body
            .as_ref()
            .and_then(|value| value.pointer("/error/type"))
            .and_then(Value::as_str),
        Some("internal")
    );
}

#[test]
fn sync_terminal_seed_path_matches_legacy_wrapper_event() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-sync-seed-match-1".to_string(),
        candidate_id: Some("cand-sync-seed-match-1".to_string()),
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
        trace_id: "trace-sync-seed-match-1".to_string(),
        report_kind: "openai_chat_sync_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:chat",
            "provider_api_format": "gemini:generate_content",
            "needs_conversion": true
        })),
        status_code: 200,
        headers: BTreeMap::new(),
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

    let legacy_event =
        build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
            .expect("legacy terminal usage should build");
    let context_seed = build_terminal_usage_context_seed(&plan, payload.report_context.as_ref());
    let payload_seed = build_sync_terminal_usage_payload_seed(&payload);
    let seed_event = build_terminal_usage_event_from_seed(build_sync_terminal_usage_seed(
        context_seed,
        payload_seed,
    ))
    .expect("seed terminal usage should build");

    assert_eq!(seed_event.event_type, legacy_event.event_type);
    assert_eq!(seed_event.request_id, legacy_event.request_id);
    assert_eq!(seed_event.data, legacy_event.data);
}

#[test]
fn sync_terminal_usage_exposes_provider_request_body_ref_as_typed_field() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-sync-body-ref-1".to_string(),
        candidate_id: Some("cand-sync-body-ref-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody {
            json_body: Some(json!({
                "model": "gpt-5.4",
                "input": "this should stay out of usage storage"
            })),
            body_bytes_b64: None,
            body_ref: Some("blob://provider-request-1".to_string()),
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
        trace_id: "trace-sync-body-ref-1".to_string(),
        report_kind: "openai_responses_sync_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:responses",
            "provider_api_format": "openai:responses",
            "trace_id": "trace-sync-body-ref-1"
        })),
        status_code: 200,
        headers: BTreeMap::new(),
        body_json: Some(json!({"id": "resp_123"})),
        client_body_json: None,
        body_base64: None,
        telemetry: None,
    };

    let event = build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert!(event.data.request_body.is_none());
    assert!(event.data.provider_request_body.is_none());
    assert_eq!(
        event.data.provider_request_body_ref.as_deref(),
        Some("blob://provider-request-1")
    );
    assert!(event
        .data
        .request_metadata
        .as_ref()
        .is_none_or(|value| { value.get("provider_request_body_ref").is_none() }));
}

#[test]
fn sync_terminal_usage_records_human_readable_request_body_sizes_in_metadata() {
    let client_body_bytes = vec![b'c'; 1024];
    let provider_body_bytes = vec![b'p'; 4096];
    let client_body_base64 = base64::engine::general_purpose::STANDARD.encode(client_body_bytes);
    let provider_body_base64 =
        base64::engine::general_purpose::STANDARD.encode(provider_body_bytes);
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-sync-body-size-1".to_string(),
        candidate_id: Some("cand-sync-body-size-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody {
            json_body: None,
            body_bytes_b64: Some(provider_body_base64),
            body_ref: None,
        },
        stream: false,
        client_api_format: "openai:chat".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.4".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let payload = GatewaySyncReportRequest {
        trace_id: "trace-sync-body-size-1".to_string(),
        report_kind: "openai_chat_sync_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:chat",
            "provider_api_format": "openai:responses",
            "needs_conversion": true,
            "original_request_body": {
                "body_bytes_b64": client_body_base64
            }
        })),
        status_code: 200,
        headers: BTreeMap::new(),
        body_json: Some(json!({"id": "resp_123"})),
        client_body_json: None,
        body_base64: None,
        telemetry: None,
    };

    let context_seed = build_terminal_usage_context_seed(&plan, payload.report_context.as_ref());
    assert_request_body_size_metadata(
        context_seed.request_metadata.as_ref(),
        "context seed should include body size metadata",
    );

    let payload_seed = build_sync_terminal_usage_payload_seed(&payload);
    let seed_event = build_terminal_usage_event_from_seed(build_sync_terminal_usage_seed(
        context_seed,
        payload_seed,
    ))
    .expect("seed usage event should build");
    assert_request_body_size_metadata(
        seed_event.data.request_metadata.as_ref(),
        "seed event should include body size metadata",
    );

    let wrapper_event =
        build_sync_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
            .expect("wrapper usage event should build");
    assert_request_body_size_metadata(
        wrapper_event.data.request_metadata.as_ref(),
        "wrapper event should include body size metadata",
    );
}

fn assert_request_body_size_metadata(metadata: Option<&Value>, message: &str) {
    let body_size = metadata
        .and_then(|metadata| metadata.get("body_size"))
        .unwrap_or_else(|| panic!("{message}: {metadata:?}"));

    assert_eq!(body_size.get("client_request_body"), Some(&json!("1 KB")));
    assert_eq!(body_size.get("provider_request_body"), Some(&json!("4 KB")));
    assert_eq!(body_size.get("provider_over_client"), Some(&json!("4x")));
}

#[test]
fn stream_terminal_usage_records_base64_response_sizes_in_metadata() {
    let provider_bytes = b"{\"usage\":{\"input_tokens\":1,\"output_tokens\":2,\"total_tokens\":3}}";
    let client_bytes = b"data: {\"id\":\"chatcmpl_123\"}\n\ndata: [DONE]\n";
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-bytes-1".to_string(),
        candidate_id: Some("cand-stream-bytes-1".to_string()),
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
        trace_id: "trace-stream-bytes-1".to_string(),
        report_kind: "openai_chat_stream_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:chat",
            "provider_api_format": "openai:responses",
            "trace_id": "trace-stream-bytes-1"
        })),
        status_code: 200,
        headers: BTreeMap::new(),
        provider_body_base64: Some(
            base64::engine::general_purpose::STANDARD.encode(provider_bytes),
        ),
        provider_body_state: Some(UsageBodyCaptureState::Inline),
        client_body_base64: Some(base64::engine::general_purpose::STANDARD.encode(client_bytes)),
        client_body_state: Some(UsageBodyCaptureState::Inline),
        terminal_summary: None,
        telemetry: None,
    };

    let event = build_stream_terminal_usage_event(&plan, payload.report_context.as_ref(), &payload)
        .expect("usage event should build");

    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|value| value.get("provider_response_body_base64_bytes"))
            .and_then(|value| value.as_u64()),
        Some(provider_bytes.len() as u64)
    );
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|value| value.get("client_response_body_base64_bytes"))
            .and_then(|value| value.as_u64()),
        Some(client_bytes.len() as u64)
    );
}

#[test]
fn stream_terminal_usage_preserves_large_sse_response_for_repo_body_storage() {
    let large_delta = "x".repeat(MAX_USAGE_CAPTURE_BYTES);
    let sse_body = format!(
        concat!(
            "event: response.created\n",
            "data: {{\"type\":\"response.created\",\"response\":{{\"id\":\"resp_123\",\"object\":\"response\",\"model\":\"gpt-5.4\",\"status\":\"in_progress\"}}}}\n\n",
            "event: response.output_text.delta\n",
            "data: {{\"type\":\"response.output_text.delta\",\"delta\":\"{delta}\"}}\n\n",
            "event: response.completed\n",
            "data: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"resp_123\",\"object\":\"response\",\"model\":\"gpt-5.4\",\"status\":\"completed\",\"usage\":{{\"input_tokens\":3,\"input_tokens_details\":{{\"cached_tokens\":2,\"cached_creation_tokens\":1}},\"output_tokens\":5,\"output_tokens_details\":{{\"reasoning_tokens\":1}},\"total_tokens\":8}}}}}}\n\n",
            "data: [DONE]\n",
        ),
        delta = large_delta
    );
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-usage-large-1".to_string(),
        candidate_id: Some("cand-stream-usage-large-1".to_string()),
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
    let payload = GatewayStreamReportRequest {
        trace_id: "trace-stream-usage-large-1".to_string(),
        report_kind: "openai_responses_stream_success".to_string(),
        report_context: Some(json!({
            "client_api_format": "openai:responses",
            "provider_api_format": "openai:responses",
        })),
        status_code: 200,
        headers: BTreeMap::new(),
        provider_body_base64: Some(base64::engine::general_purpose::STANDARD.encode(&sse_body)),
        provider_body_state: Some(UsageBodyCaptureState::Truncated),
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
        event
            .data
            .response_body
            .as_ref()
            .and_then(|value| value.get("chunks"))
            .and_then(Value::as_array)
            .and_then(|chunks| chunks.get(1))
            .and_then(|value| value.get("delta"))
            .and_then(Value::as_str),
        Some(large_delta.as_str())
    );
}
