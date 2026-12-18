use super::*;

#[test]
fn builds_upsert_record_from_terminal_event() {
    let record = build_upsert_usage_record_from_event(&UsageEvent {
        event_type: UsageEventType::Completed,
        request_id: "req-1".to_string(),
        timestamp_ms: 1_700_000_000_000,
        data: UsageEventData {
            user_id: Some("user-1".to_string()),
            api_key_id: Some("key-1".to_string()),
            provider_name: "OpenAI".to_string(),
            model: "gpt-5".to_string(),
            api_format: Some("openai:chat".to_string()),
            endpoint_api_format: Some("openai:chat".to_string()),
            input_tokens: Some(10),
            output_tokens: Some(20),
            total_tokens: Some(30),
            status_code: Some(200),
            ..UsageEventData::default()
        },
    })
    .expect("record should build");

    assert_eq!(record.request_id, "req-1");
    assert_eq!(record.status, "completed");
    assert_eq!(record.billing_status, "pending");
    assert_eq!(record.total_tokens, Some(30));
}

#[test]
fn pending_usage_records_stay_lightweight() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-pending-usage-1".to_string(),
        candidate_id: Some("cand-pending-usage-1".to_string()),
        provider_name: Some("Codex Proxy".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/messages".to_string(),
        headers: BTreeMap::from([(
            "authorization".to_string(),
            "Bearer pending-secret".to_string(),
        )]),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "gpt-5.4",
            "messages": [{"role": "user", "content": "hello"}],
            "reasoning": {"effort": "max"}
        })),
        stream: false,
        client_api_format: "claude:messages".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.4".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };

    let record = build_pending_usage_record(
        &plan,
        Some(&json!({
            "candidate_id": "cand-pending-usage-1",
            "candidate_index": 0,
            "key_name": "codex-upstream",
            "planner_kind": "claude_cli_sync",
            "route_family": "claude",
            "route_kind": "cli",
            "execution_path": "local_execution_runtime_miss",
            "local_execution_runtime_miss_reason": "all_candidates_skipped",
            "original_headers": {"authorization": "Bearer upstream-secret"},
            "original_request_body": {"messages": [{"content": "should not be persisted in pending"}]},
            "provider_request_headers": {"authorization": "Bearer provider-secret"},
            "provider_request_body": {"input": "should not be persisted in pending"}
        })),
        1_700_000_000,
    )
    .expect("pending usage should build");

    assert_eq!(record.status, "pending");
    assert_eq!(record.billing_status, "pending");
    assert!(record.request_headers.is_none());
    assert!(record.request_body.is_none());
    assert!(record.provider_request_headers.is_none());
    assert!(record.provider_request_body.is_none());
    assert_eq!(record.provider_id.as_deref(), Some("provider-1"));
    assert_eq!(record.provider_endpoint_id.as_deref(), Some("endpoint-1"));
    assert_eq!(record.provider_api_key_id.as_deref(), Some("key-1"));
    assert_eq!(record.candidate_id.as_deref(), Some("cand-pending-usage-1"));
    assert_eq!(record.candidate_index, Some(0));
    assert_eq!(record.key_name.as_deref(), Some("codex-upstream"));
    assert_eq!(record.planner_kind.as_deref(), Some("claude_cli_sync"));
    assert_eq!(record.route_family.as_deref(), Some("claude"));
    assert_eq!(record.route_kind.as_deref(), Some("cli"));
    assert_eq!(
        record.execution_path.as_deref(),
        Some("local_execution_runtime_miss")
    );
    assert_eq!(
        record.local_execution_runtime_miss_reason.as_deref(),
        Some("all_candidates_skipped")
    );
    let metadata = record
        .request_metadata
        .as_ref()
        .and_then(Value::as_object)
        .expect("pending usage should only keep lightweight request metadata");
    assert_eq!(
        metadata.get("provider_reasoning_effort"),
        Some(&json!("max"))
    );
    let body_size = metadata
        .get("body_size")
        .and_then(Value::as_object)
        .expect("pending usage should keep request body size metadata");
    assert_eq!(
        body_size.get("basis"),
        Some(&json!(
            "serialized gateway request bodies after normalization"
        ))
    );
    assert!(body_size.get("client_request_body").is_some());
    assert!(body_size.get("provider_request_body").is_some());
    assert!(body_size.get("provider_over_client").is_some());
}

#[test]
fn pending_usage_event_round_trips_to_lightweight_upsert_record() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-pending-event-1".to_string(),
        candidate_id: Some("cand-pending-event-1".to_string()),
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

    let event = build_pending_usage_event_from_owned_seed(
        super::super::build_lifecycle_usage_seed(
            &plan,
            Some(&json!({
                "candidate_id": "cand-pending-event-1",
                "candidate_index": 3,
                "routing_group_id": "group-free",
                "routing_group_name": "免费分组",
                "routing_group_billing_multiplier": 0.0,
                "billing_multiplier_snapshot": {
                    "version": 1,
                    "factors": {"routing_group": 0.0},
                    "multiplier": 0.0
                },
                "websocket_mode": true,
                "websocket_transport": "responses",
                "original_request_body": {"messages": [{"content": "omit me"}]},
                "provider_request_body": {
                    "input": [{"type": "compaction_trigger"}]
                }
            })),
        ),
        1_700_000_020,
    )
    .expect("pending usage event should build");
    let record = build_upsert_usage_record_from_event(&event).expect("record should build");

    assert_eq!(event.event_type, UsageEventType::Pending);
    assert_eq!(record.request_id, "req-pending-event-1");
    assert_eq!(record.status, "pending");
    assert_eq!(record.billing_status, "pending");
    assert_eq!(record.request_type.as_deref(), Some("compact"));
    assert_eq!(record.finalized_at_unix_secs, None);
    assert_eq!(record.updated_at_unix_secs, 1_700_000_020);
    assert!(record.request_body.is_none());
    assert!(record.provider_request_body.is_none());
    assert_eq!(record.candidate_id.as_deref(), Some("cand-pending-event-1"));
    assert_eq!(record.candidate_index, Some(3));
    let metadata = record.request_metadata.as_ref().expect("routing snapshot");
    assert_eq!(metadata["routing_group_id"], "group-free");
    assert_eq!(metadata["routing_group_name"], "免费分组");
    assert_eq!(metadata["routing_group_billing_multiplier"], 0.0);
    assert_eq!(
        aether_data_contracts::repository::usage::billing_multiplier_snapshot(Some(metadata))
            .unwrap()
            .unwrap()
            .multiplier(),
        0.0
    );
    assert_eq!(
        record
            .request_metadata
            .as_ref()
            .and_then(Value::as_object)
            .and_then(|metadata| metadata.get("websocket_mode")),
        Some(&json!(true))
    );
    assert_eq!(
        record
            .request_metadata
            .as_ref()
            .and_then(Value::as_object)
            .and_then(|metadata| metadata.get("websocket_transport")),
        Some(&json!("responses"))
    );
}

#[test]
fn streaming_usage_event_round_trips_to_lightweight_upsert_record() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-streaming-event-1".to_string(),
        candidate_id: Some("cand-streaming-event-1".to_string()),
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
        stream: true,
        client_api_format: "claude:messages".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.4".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };

    let event = build_streaming_usage_event_from_owned_seed(
        super::super::build_lifecycle_usage_seed(
            &plan,
            Some(&json!({
                "candidate_id": "cand-streaming-event-1",
                "candidate_index": 4,
                "routing_group_id": "group-discount",
                "routing_group_name": "折扣分组",
                "routing_group_billing_multiplier": 0.5,
                "billing_multiplier_snapshot": {
                    "version": 1,
                    "factors": {"routing_group": 0.5},
                    "multiplier": 0.5
                },
                "provider_request_body": {"input": "omit me"}
            })),
        ),
        200,
        None,
        1_700_000_030,
    )
    .expect("streaming usage event should build");
    let record = build_upsert_usage_record_from_event(&event).expect("record should build");

    assert_eq!(event.event_type, UsageEventType::Streaming);
    assert_eq!(record.request_id, "req-streaming-event-1");
    assert_eq!(record.status, "streaming");
    assert_eq!(record.billing_status, "pending");
    assert_eq!(record.status_code, Some(200));
    assert_eq!(record.finalized_at_unix_secs, None);
    assert_eq!(record.updated_at_unix_secs, 1_700_000_030);
    assert!(record.request_body.is_none());
    assert!(record.provider_request_body.is_none());
    assert_eq!(
        record.candidate_id.as_deref(),
        Some("cand-streaming-event-1")
    );
    assert_eq!(record.candidate_index, Some(4));
    let metadata = record.request_metadata.as_ref().expect("routing snapshot");
    assert_eq!(metadata["routing_group_id"], "group-discount");
    assert_eq!(metadata["routing_group_name"], "折扣分组");
    assert_eq!(metadata["routing_group_billing_multiplier"], 0.5);
    assert_eq!(
        aether_data_contracts::repository::usage::billing_multiplier_snapshot(Some(metadata))
            .unwrap()
            .unwrap()
            .multiplier(),
        0.5
    );
}

#[test]
fn lifecycle_routing_snapshot_preserves_legacy_factors_and_invalid_markers() {
    use aether_data_contracts::repository::usage::billing_multiplier_snapshot;

    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-lifecycle-snapshot".to_string(),
        candidate_id: None,
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"model": "gpt-5.4"})),
        stream: true,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.4".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };

    for (snapshot, expected_multiplier) in [
        (json!({"routing_group_billing_multiplier": 2.0}), Some(2.0)),
        (json!({"routing_group_billing_multiplier": -1}), None),
        (
            json!({
                "routing_group_billing_multiplier": 0.5,
                "billing_multiplier_snapshot": null
            }),
            None,
        ),
        (
            json!({
                "routing_group_billing_multiplier": 0.5,
                "billing_multiplier_snapshot": {
                    "version": 1,
                    "factors": {"routing_group": 2.0},
                    "multiplier": 1.0
                }
            }),
            None,
        ),
    ] {
        let mut context = snapshot;
        context["routing_group_id"] = json!("group-1");
        context["routing_group_name"] = json!("请求时分组");
        context["original_request_body"] = json!({"secret": "do not capture"});
        context["billing_snapshot"] = json!({"payload": "x".repeat(32 * 1024)});
        let seed = super::super::build_lifecycle_usage_seed(&plan, Some(&context));
        let pending_event =
            build_pending_usage_event_from_owned_seed(seed.clone(), 1_700_000_000).unwrap();
        let streaming_event =
            build_streaming_usage_event_from_owned_seed(seed.clone(), 200, None, 1_700_000_001)
                .unwrap();
        let records = [
            build_pending_usage_record(&plan, Some(&context), 1_700_000_000).unwrap(),
            build_streaming_usage_record(&plan, Some(&context), 200, None, 1_700_000_001).unwrap(),
            build_upsert_usage_record_from_event(&pending_event).unwrap(),
            build_upsert_usage_record_from_event(&streaming_event).unwrap(),
        ];

        for metadata in
            std::iter::once(seed.request_metadata.as_ref()).chain(records.iter().map(|record| {
                assert!(record.request_body.is_none());
                assert!(record.provider_request_body.is_none());
                record.request_metadata.as_ref()
            }))
        {
            let metadata = metadata.expect("lifecycle routing snapshot");
            assert_eq!(metadata["routing_group_id"], "group-1");
            assert_eq!(metadata["routing_group_name"], "请求时分组");
            assert!(metadata.get("original_request_body").is_none());
            assert!(metadata.get("billing_snapshot").is_none());
            if let Some(expected) = expected_multiplier {
                assert_eq!(
                    billing_multiplier_snapshot(Some(metadata))
                        .unwrap()
                        .unwrap()
                        .multiplier(),
                    expected
                );
            } else {
                assert_eq!(
                    metadata.get("billing_multiplier_snapshot"),
                    Some(&Value::Null)
                );
                assert!(billing_multiplier_snapshot(Some(metadata)).is_err());
            }
        }
    }
}

#[test]
fn pending_usage_record_preserves_standalone_key_metadata() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-pending-standalone-1".to_string(),
        candidate_id: None,
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"model": "gpt-5.4"})),
        stream: false,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.4".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };

    let record = build_pending_usage_record(
        &plan,
        Some(&json!({
            "api_key_is_standalone": true,
            "client_ip": "203.0.113.8",
            "user_agent": "Claude-Code/1.0"
        })),
        1_700_000_000,
    )
    .expect("pending usage should build");

    let metadata = record
        .request_metadata
        .as_ref()
        .and_then(Value::as_object)
        .expect("pending usage should keep request metadata");
    assert_eq!(metadata.get("api_key_is_standalone"), Some(&json!(true)));
    assert_eq!(metadata.get("client_ip"), Some(&json!("203.0.113.8")));
    assert_eq!(metadata.get("client_family"), Some(&json!("claude_code")));
    assert!(metadata.get("user_agent").is_none());
    let body_size = metadata
        .get("body_size")
        .and_then(Value::as_object)
        .expect("pending usage should keep request body size metadata");
    assert_eq!(
        body_size.get("basis"),
        Some(&json!(
            "serialized gateway request bodies after normalization"
        ))
    );
    assert!(body_size.get("provider_request_body").is_some());
    assert!(body_size.get("client_request_body").is_none());
    assert!(body_size.get("provider_over_client").is_none());
}

#[test]
fn streaming_usage_records_stay_lightweight_by_default() {
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-streaming-usage-1".to_string(),
        candidate_id: Some("cand-streaming-usage-1".to_string()),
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
        stream: true,
        client_api_format: "claude:messages".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5.4".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };

    let record = build_streaming_usage_record(
        &plan,
        Some(&json!({
            "candidate_id": "cand-streaming-usage-1",
            "original_request_body": {"messages": [{"content": "omit me"}]},
            "provider_request_body": {"input": "omit me too"}
        })),
        200,
        None,
        1_700_000_010,
    )
    .expect("streaming usage should build");

    assert_eq!(record.status, "streaming");
    assert_eq!(record.billing_status, "pending");
    assert_eq!(record.status_code, Some(200));
    assert!(record.request_headers.is_none());
    assert!(record.request_body.is_none());
    assert!(record.provider_request_headers.is_none());
    assert!(record.provider_request_body.is_none());
    assert!(record.response_headers.is_none());
    assert!(record.client_response_headers.is_none());
}
