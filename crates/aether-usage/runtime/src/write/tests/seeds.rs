use super::*;

#[test]
fn lifecycle_seed_builder_sanitizes_manual_request_metadata() {
    let record = build_pending_usage_record_from_seed(
        &LifecycleUsageSeed {
            request_id: "req-lifecycle-manual-1".to_string(),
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
            api_format: Some("openai:chat".to_string()),
            api_family: Some("openai".to_string()),
            endpoint_kind: Some("chat".to_string()),
            endpoint_api_format: Some("openai:chat".to_string()),
            provider_api_family: Some("openai".to_string()),
            provider_endpoint_kind: Some("chat".to_string()),
            has_format_conversion: Some(false),
            is_stream: false,
            body_states: UsageBodyStatesSeed::default(),
            routing: UsageRoutingSeed {
                candidate_id: Some("cand-1".to_string()),
                ..UsageRoutingSeed::default()
            },
            request_metadata: Some(json!({
                "billing_snapshot": {
                    "payload": "x".repeat(32 * 1024)
                }
            })),
        },
        1_700_000_000,
    )
    .expect("pending record should build");

    assert_eq!(record.candidate_id.as_deref(), Some("cand-1"));
    assert_eq!(record.request_metadata, None);
}

#[test]
fn usage_event_data_seed_preserves_headers_before_outcome_paths_use_it() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-seed-sanitize-1".to_string(),
        candidate_id: Some("cand-seed-sanitize-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/chat/completions".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"model": "gpt-5"})),
        stream: false,
        client_api_format: "openai:chat".to_string(),
        provider_api_format: "openai:chat".to_string(),
        model_name: Some("gpt-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };

    let data = build_usage_event_data_seed(
        &plan,
        Some(&json!({
            "original_headers": {
                "authorization": "Bearer outcome-secret",
                "accept": "application/json"
            },
            "original_request_body": {
                "payload": "x".repeat(MAX_USAGE_CAPTURE_BYTES + 1)
            }
        })),
    );

    assert_eq!(
        data.request_headers,
        Some(json!({
            "authorization": "Bearer outcome-secret",
            "accept": "application/json"
        }))
    );
    assert_eq!(
        data.request_body,
        Some(json!({
            "payload": "x".repeat(MAX_USAGE_CAPTURE_BYTES + 1)
        }))
    );
}

#[test]
fn usage_event_data_seed_preserves_timing_and_runtime_body_metadata() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-seed-metadata-1".to_string(),
        candidate_id: Some("cand-seed-metadata-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/chat/completions".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"model": "gpt-5"})),
        stream: false,
        client_api_format: "openai:chat".to_string(),
        provider_api_format: "openai:chat".to_string(),
        model_name: Some("gpt-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };

    let data = build_usage_event_data_seed(
        &plan,
        Some(&json!({
            "trace_id": "trace-seed-metadata-1",
            "end_to_end_time_ms": 10_626,
            "end_to_end_first_byte_time_ms": 10_120,
            "db_timings_ms": {"query_count": 2},
            "original_request_body": {"messages": []}
        })),
    );
    let metadata = data
        .request_metadata
        .as_ref()
        .and_then(Value::as_object)
        .expect("request metadata should be preserved");

    assert_eq!(metadata.get("end_to_end_time_ms"), Some(&json!(10_626)));
    assert_eq!(
        metadata.get("end_to_end_first_byte_time_ms"),
        Some(&json!(10_120))
    );
    assert_eq!(metadata.get("db_timings_ms"), None);
    assert_eq!(
        metadata.get("trace_id"),
        Some(&json!("trace-seed-metadata-1"))
    );
    let body_size = metadata
        .get("body_size")
        .and_then(Value::as_object)
        .expect("runtime body size metadata should remain");
    assert!(body_size.get("client_request_body").is_some());
    assert!(body_size.get("provider_request_body").is_some());
}

#[test]
fn describing_request_bodies_matches_the_capturing_seed_apart_from_the_bodies() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-seed-describe-1".to_string(),
        candidate_id: Some("cand-seed-describe-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/chat/completions".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "gpt-5",
            "service_tier": "priority",
            "reasoning": {"effort": "high"}
        })),
        stream: false,
        client_api_format: "openai:chat".to_string(),
        provider_api_format: "openai:chat".to_string(),
        model_name: Some("gpt-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let report_context = json!({
        "client_api_format": "openai:chat",
        "provider_api_format": "openai:chat",
        "original_request_body": {"model": "gpt-5", "messages": []},
        "original_headers": {"accept": "application/json"}
    });

    let captured = build_usage_event_data_seed(&plan, Some(&report_context));
    let described =
        build_usage_event_data_seed_describing_request_bodies(&plan, Some(&report_context));

    // Only the two heavy values differ.
    assert!(captured.request_body.is_some());
    assert!(captured.provider_request_body.is_some());
    assert_eq!(described.request_body, None);
    assert_eq!(described.provider_request_body, None);

    // Everything a terminal write reads to decide what to do with the stored
    // capture is identical, so the described seed preserves it rather than
    // clearing it.
    assert_eq!(
        described.request_body_state,
        Some(UsageBodyCaptureState::Inline)
    );
    assert_eq!(
        described.provider_request_body_state,
        Some(UsageBodyCaptureState::Inline)
    );
    assert_eq!(described.request_body_state, captured.request_body_state);
    assert_eq!(
        described.provider_request_body_state,
        captured.provider_request_body_state
    );
    assert_eq!(described.request_body_ref, captured.request_body_ref);
    assert_eq!(
        described.provider_request_body_ref,
        captured.provider_request_body_ref
    );
    assert_eq!(described.request_type, captured.request_type);
    assert_eq!(described.request_metadata, captured.request_metadata);
    assert_eq!(
        described.provider_request_headers,
        captured.provider_request_headers
    );
    assert_eq!(described.request_headers, captured.request_headers);
}

#[test]
fn describing_request_bodies_keeps_the_unavailable_marker_for_raw_bodies() {
    let mut plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-seed-describe-2".to_string(),
        candidate_id: None,
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/chat/completions".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"model": "gpt-5"})),
        stream: false,
        client_api_format: "openai:chat".to_string(),
        provider_api_format: "openai:chat".to_string(),
        model_name: Some("gpt-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    plan.body.json_body = None;
    plan.body.body_bytes_b64 = Some("eyJtb2RlbCI6ICJncHQtNSJ9".to_string());

    let described = build_usage_event_data_seed_describing_request_bodies(&plan, None);

    assert_eq!(
        described.provider_request_body_state,
        Some(UsageBodyCaptureState::Unavailable)
    );
}
