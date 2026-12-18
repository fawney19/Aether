use super::*;

#[tokio::test]
async fn body_capture_policy_read_failure_is_short_cached_as_default() {
    let runtime = UsageRuntime::new(UsageRuntimeConfig {
        enabled: true,
        ..UsageRuntimeConfig::default()
    })
    .expect("usage runtime should build");
    let store = FailingPolicyUsageStore::default();

    let first = runtime.body_capture_policy_for(&store).await;
    assert!(first.is_err(), "first failed read should be surfaced");

    let second = runtime
        .body_capture_policy_for(&store)
        .await
        .expect("short cached fallback should be returned");
    let third = runtime
        .body_capture_policy_for(&store)
        .await
        .expect("short cached fallback should be reused");

    assert_eq!(second, UsageBodyCapturePolicy::default());
    assert_eq!(third, UsageBodyCapturePolicy::default());
    assert_eq!(
        store.policy_reads.load(Ordering::Acquire),
        1,
        "policy read failures should be short cached to avoid concurrent DB storms"
    );
}

#[test]
fn preserve_request_facts_ignores_post_capture_truncation_placeholders() {
    let truncated = json!({
        "truncated": true,
        "reason": "body_capture_limit_exceeded"
    });
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "req-truncated-preserve",
        UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-5".to_string(),
            request_body: Some(truncated.clone()),
            request_body_state: Some(UsageBodyCaptureState::Truncated),
            provider_request_body: Some(truncated),
            provider_request_body_state: Some(UsageBodyCaptureState::Truncated),
            request_metadata: Some(json!({
                "requested_reasoning_effort": "xhigh",
                "provider_reasoning_effort": "max",
                "provider_service_tier": "priority"
            })),
            ..UsageEventData::default()
        },
    );

    preserve_request_facts(&mut event);

    let metadata = event
        .data
        .request_metadata
        .as_ref()
        .expect("metadata remains");
    assert_eq!(metadata["requested_reasoning_effort"], "xhigh");
    assert_eq!(metadata["provider_reasoning_effort"], "max");
    assert_eq!(metadata["provider_service_tier"], "priority");
}

#[test]
fn preserve_request_facts_clears_stale_facts_when_final_bodies_are_missing() {
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "req-missing-final-body",
        UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-5".to_string(),
            request_body_state: Some(UsageBodyCaptureState::None),
            provider_request_body_state: Some(UsageBodyCaptureState::None),
            request_metadata: Some(json!({
                "requested_reasoning_effort": "xhigh",
                "provider_reasoning_effort": "max",
                "provider_service_tier": "priority",
                "provider_actual_service_tier": "priority"
            })),
            ..UsageEventData::default()
        },
    );

    preserve_request_facts(&mut event);

    let metadata = event
        .data
        .request_metadata
        .as_ref()
        .expect("response audit fact remains");
    assert!(metadata.get("requested_reasoning_effort").is_none());
    assert!(metadata.get("provider_reasoning_effort").is_none());
    assert!(metadata.get("provider_service_tier").is_none());
    assert_eq!(metadata["provider_actual_service_tier"], "priority");
}

#[test]
fn event_capture_budget_full_policy_preserves_facts_before_zero_budget_and_database_mapping() {
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "event-capture-budget-facts",
        UsageEventData {
            provider_name: "openai".to_string(),
            model: "gpt-5.6-sol".to_string(),
            endpoint_api_format: Some("openai:responses".to_string()),
            input_tokens: Some(100),
            output_tokens: Some(500),
            total_tokens: Some(600),
            cache_creation_input_tokens: Some(25),
            cache_read_input_tokens: Some(0),
            request_body: Some(json!({"reasoning": {"effort": "high"}})),
            provider_request_body: Some(json!({
                "model": "gpt-5.6-sol", "reasoning": {"effort": "medium"},
                "service_tier": "priority"
            })),
            response_body: Some(json!({"service_tier": "Default"})),
            request_metadata: Some(json!({
                "plan_usage_reservation_token": "550e8400-e29b-41d4-a716-446655440000"
            })),
            ..UsageEventData::default()
        },
    );
    preserve_request_facts(&mut event);
    preserve_provider_response_facts(&mut event);
    apply_usage_body_capture_policy_to_event(
        UsageBodyCapturePolicy {
            record_level: UsageRequestRecordLevel::Full,
            ..UsageBodyCapturePolicy::default()
        },
        &mut event,
    );
    let budget = Arc::new(crate::event_capture_budget::EventCaptureMemoryBudget::new(
        0,
    ));
    event.data.apply_capture_memory_budget(Arc::clone(&budget));
    let record = crate::build_upsert_usage_record_from_event(&event).expect("database mapping");
    assert_eq!(record.input_tokens, Some(100));
    assert_eq!(record.output_tokens, Some(500));
    assert_eq!(record.cache_creation_input_tokens, Some(25));
    assert_eq!(record.cache_read_input_tokens, Some(0));
    assert!(record.request_body.is_none());
    assert!(record.provider_request_body.is_none());
    assert!(record.response_body.is_none());
    assert_eq!(
        record.provider_request_body_state,
        Some(UsageBodyCaptureState::Truncated)
    );
    let metadata = record.request_metadata.expect("preserved billing facts");
    assert_eq!(metadata["requested_reasoning_effort"], "high");
    assert_eq!(metadata["provider_reasoning_effort"], "medium");
    assert_eq!(metadata["provider_service_tier"], "priority");
    assert_eq!(metadata["provider_actual_service_tier"], "default");
    assert_eq!(metadata["provider_cache_ttl_minutes"], 30);
    assert_eq!(
        metadata["plan_usage_reservation_token"],
        "550e8400-e29b-41d4-a716-446655440000"
    );
    assert_eq!(budget.retained_bytes(), 0);
}

#[test]
fn basic_request_record_level_strips_body_capture_but_preserves_derived_fields() {
    let mut event = UsageEvent::new(
        UsageEventType::Failed,
        "req-basic-1",
        UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-5".to_string(),
            total_tokens: Some(42),
            error_message: Some("upstream failed".to_string()),
            request_body: Some(json!({
                "messages":[{"role":"user","content":"hello"}],
                "reasoning": {"effort": "xhigh"}
            })),
            request_body_ref: Some("usage://request/req-basic-1/request_body".to_string()),
            provider_request_body: Some(json!({
                "model":"gpt-5",
                "reasoning": {"effort": "max"},
                "service_tier": "priority"
            })),
            provider_request_body_ref: Some(
                "usage://request/req-basic-1/provider_request_body".to_string(),
            ),
            response_body: Some(json!({
                "error":{"message":"bad gateway"},
                "service_tier": "Default"
            })),
            response_body_ref: Some("usage://request/req-basic-1/response_body".to_string()),
            client_response_body: Some(json!({"detail":"bad gateway"})),
            client_response_body_ref: Some(
                "usage://request/req-basic-1/client_response_body".to_string(),
            ),
            request_metadata: Some(json!({
                "requested_reasoning_effort": "low",
                "provider_reasoning_effort": "medium",
                "provider_service_tier": "standard"
            })),
            ..UsageEventData::default()
        },
    );

    preserve_request_facts(&mut event);
    preserve_provider_response_facts(&mut event);
    apply_usage_body_capture_policy_to_event(
        UsageBodyCapturePolicy {
            record_level: UsageRequestRecordLevel::Basic,
            ..UsageBodyCapturePolicy::default()
        },
        &mut event,
    );

    assert_eq!(event.data.total_tokens, Some(42));
    assert_eq!(event.data.error_message.as_deref(), Some("upstream failed"));
    assert!(event.data.request_body.is_none());
    assert!(event.data.request_body_ref.is_none());
    assert!(event.data.provider_request_body.is_none());
    assert!(event.data.provider_request_body_ref.is_none());
    assert!(event.data.response_body.is_none());
    assert!(event.data.response_body_ref.is_none());
    assert!(event.data.client_response_body.is_none());
    assert!(event.data.client_response_body_ref.is_none());
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|metadata| metadata.get("requested_reasoning_effort"))
            .and_then(serde_json::Value::as_str),
        Some("xhigh")
    );
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|metadata| metadata.get("provider_reasoning_effort"))
            .and_then(serde_json::Value::as_str),
        Some("max")
    );
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|metadata| metadata.get("provider_service_tier"))
            .and_then(serde_json::Value::as_str),
        Some("priority")
    );
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|metadata| metadata.get("provider_actual_service_tier"))
            .and_then(serde_json::Value::as_str),
        Some("default")
    );
}
