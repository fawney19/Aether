use crate::facts::UsageBodyCaptureState;

use crate::{UsageEvent, UsageEventData, UsageEventType};

use super::build_upsert_usage_record_from_event;

#[test]
fn capture_retention_follows_event_bodies_into_record_and_its_clones() {
    use crate::facts::{usage_json_heap_estimate, UsageCaptureMemoryBudget};
    use std::sync::Arc;

    let body = serde_json::Value::String("retained diagnostic".repeat(8));
    let estimate = 4 * (std::mem::size_of::<serde_json::Value>() + usage_json_heap_estimate(&body));
    let budget = Arc::new(UsageCaptureMemoryBudget::new(3 * estimate));
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "retained-record",
        UsageEventData {
            provider_name: "provider".to_owned(),
            model: "model".to_owned(),
            input_tokens: Some(5),
            output_tokens: Some(7),
            cache_read_input_tokens: Some(0),
            request_body: Some(body.clone()),
            provider_request_body: Some(body.clone()),
            response_body: Some(body.clone()),
            client_response_body: Some(body),
            ..UsageEventData::default()
        },
    );
    event.data.apply_capture_memory_budget(Arc::clone(&budget));
    assert_eq!(budget.retained_bytes(), estimate);
    let record = build_upsert_usage_record_from_event(&event).unwrap();
    assert_eq!(budget.retained_bytes(), 2 * estimate);
    drop(event);
    assert_eq!(budget.retained_bytes(), estimate);
    let cloned = record.clone();
    assert_eq!(budget.retained_bytes(), 2 * estimate);
    assert_eq!(cloned.cache_read_input_tokens, Some(0));
    assert_eq!(cloned.response_body, record.response_body);
    drop(record);
    assert_eq!(budget.retained_bytes(), estimate);
    drop(cloned);
    assert_eq!(budget.retained_bytes(), 0);
}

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
            request_body: Some(serde_json::json!({
                "reasoning": { "effort": "xhigh" }
            })),
            provider_request_body: Some(serde_json::json!({
                "reasoning": { "effort": "max" },
                "service_tier": "priority"
            })),
            request_metadata: Some(serde_json::json!({
                "provider_actual_service_tier": "default"
            })),
            ..UsageEventData::default()
        },
    })
    .expect("record should build");

    assert_eq!(record.request_id, "req-1");
    assert_eq!(record.status, "completed");
    assert_eq!(record.billing_status, "pending");
    assert_eq!(record.total_tokens, Some(30));
    assert_eq!(
        record
            .request_metadata
            .as_ref()
            .and_then(|value| value.get("requested_reasoning_effort"))
            .and_then(serde_json::Value::as_str),
        Some("xhigh")
    );
    assert_eq!(
        record
            .request_metadata
            .as_ref()
            .and_then(|value| value.get("provider_reasoning_effort"))
            .and_then(serde_json::Value::as_str),
        Some("max")
    );
    assert_eq!(
        record
            .request_metadata
            .as_ref()
            .and_then(|value| value.get("provider_service_tier"))
            .and_then(serde_json::Value::as_str),
        Some("priority")
    );
    assert_eq!(
        record
            .request_metadata
            .as_ref()
            .and_then(|value| value.get("provider_actual_service_tier"))
            .and_then(serde_json::Value::as_str),
        Some("default")
    );
    assert_eq!(record.finalized_at_unix_secs, Some(1_700_000_000));
}

#[test]
fn truncated_request_placeholders_preserve_pre_capture_request_facts() {
    let truncated = serde_json::json!({
        "truncated": true,
        "reason": "body_capture_limit_exceeded",
        "max_bytes": 128,
        "source_bytes": 2048,
        "value_kind": "object"
    });
    let record = build_upsert_usage_record_from_event(&UsageEvent {
        event_type: UsageEventType::Completed,
        request_id: "req-truncated-request-facts".to_string(),
        timestamp_ms: 1_700_000_000_000,
        data: UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-5".to_string(),
            api_format: Some("openai:responses".to_string()),
            endpoint_api_format: Some("openai:responses".to_string()),
            request_body: Some(truncated.clone()),
            request_body_state: Some(UsageBodyCaptureState::Truncated),
            provider_request_body: Some(truncated),
            provider_request_body_state: Some(UsageBodyCaptureState::Truncated),
            request_metadata: Some(serde_json::json!({
                "requested_reasoning_effort": "xhigh",
                "provider_reasoning_effort": "max",
                "provider_service_tier": "priority"
            })),
            ..UsageEventData::default()
        },
    })
    .expect("record should build");

    let metadata = record
        .request_metadata
        .as_ref()
        .expect("derived request facts should remain");
    assert_eq!(metadata["requested_reasoning_effort"], "xhigh");
    assert_eq!(metadata["provider_reasoning_effort"], "max");
    assert_eq!(metadata["provider_service_tier"], "priority");
}

#[test]
fn disabled_reference_and_unavailable_bodies_preserve_pre_capture_request_facts() {
    for state in [
        UsageBodyCaptureState::Disabled,
        UsageBodyCaptureState::Reference,
        UsageBodyCaptureState::Unavailable,
    ] {
        let record = build_upsert_usage_record_from_event(&UsageEvent {
            event_type: UsageEventType::Completed,
            request_id: format!("req-preserved-{state:?}"),
            timestamp_ms: 1_700_000_000_000,
            data: UsageEventData {
                provider_name: "OpenAI".to_string(),
                model: "gpt-5".to_string(),
                request_body_state: Some(state),
                provider_request_body_state: Some(state),
                request_metadata: Some(serde_json::json!({
                    "requested_reasoning_effort": "xhigh",
                    "provider_reasoning_effort": "max",
                    "provider_service_tier": "priority"
                })),
                ..UsageEventData::default()
            },
        })
        .expect("record should build");

        let metadata = record
            .request_metadata
            .as_ref()
            .expect("derived request facts should remain");
        assert_eq!(metadata["requested_reasoning_effort"], "xhigh");
        assert_eq!(metadata["provider_reasoning_effort"], "max");
        assert_eq!(metadata["provider_service_tier"], "priority");
    }
}

#[test]
fn missing_or_complete_factless_final_bodies_clear_stale_request_facts() {
    let cases = [
        ("typed-missing", Some(UsageBodyCaptureState::None), None),
        (
            "typed-missing-with-stale-body",
            Some(UsageBodyCaptureState::None),
            Some(serde_json::json!({
                "reasoning_effort": "xhigh",
                "service_tier": "priority"
            })),
        ),
        ("untyped-missing", None, None),
        (
            "inline-without-facts",
            Some(UsageBodyCaptureState::Inline),
            Some(serde_json::json!({"model": "gpt-5"})),
        ),
    ];

    for (name, state, body) in cases {
        let record = build_upsert_usage_record_from_event(&UsageEvent {
            event_type: UsageEventType::Completed,
            request_id: format!("req-clear-{name}"),
            timestamp_ms: 1_700_000_000_000,
            data: UsageEventData {
                provider_name: "OpenAI".to_string(),
                model: "gpt-5".to_string(),
                request_body: body.clone(),
                request_body_state: state,
                provider_request_body: body,
                provider_request_body_state: state,
                request_metadata: Some(serde_json::json!({
                    "trace_id": "trace-1",
                    "requested_reasoning_effort": "xhigh",
                    "provider_reasoning_effort": "max",
                    "provider_service_tier": "priority",
                    "provider_actual_service_tier": "priority"
                })),
                ..UsageEventData::default()
            },
        })
        .expect("record should build");

        let metadata = record
            .request_metadata
            .as_ref()
            .expect("audit facts remain");
        assert_eq!(metadata["trace_id"], "trace-1");
        assert_eq!(metadata["provider_actual_service_tier"], "priority");
        assert!(metadata.get("requested_reasoning_effort").is_none());
        assert!(metadata.get("provider_reasoning_effort").is_none());
        assert!(metadata.get("provider_service_tier").is_none());
    }
}

#[test]
fn cancelled_terminal_record_is_void_for_billing() {
    let record = build_upsert_usage_record_from_event(&UsageEvent {
        event_type: UsageEventType::Cancelled,
        request_id: "req-cancelled".to_string(),
        timestamp_ms: 1_700_000_000_000,
        data: UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-5".to_string(),
            input_tokens: Some(10),
            output_tokens: Some(20),
            total_tokens: Some(30),
            total_cost_usd: Some(0.03),
            actual_total_cost_usd: Some(0.02),
            status_code: Some(499),
            response_time_ms: Some(200),
            first_byte_time_ms: Some(50),
            ..UsageEventData::default()
        },
    })
    .expect("record should build");

    assert_eq!(record.status, "cancelled");
    assert_eq!(record.billing_status, "void");
    assert_eq!(record.total_tokens, Some(30));
    assert_eq!(record.total_cost_usd, Some(0.03));
    assert_eq!(record.actual_total_cost_usd, Some(0.02));
    assert_eq!(record.status_code, Some(499));
    assert_eq!(record.response_time_ms, Some(200));
    assert_eq!(record.first_byte_time_ms, Some(50));
}

#[test]
fn cancelled_request_fee_keeps_cancelled_status_and_pending_billing() {
    let event = UsageEvent::new(
        UsageEventType::Cancelled,
        "req-cancelled-fee",
        UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-5".to_string(),
            total_cost_usd: Some(0.02),
            actual_total_cost_usd: Some(0.01),
            request_metadata: Some(serde_json::json!({"cancelled_request_fee": true})),
            ..Default::default()
        },
    );
    let record = build_upsert_usage_record_from_event(&event).unwrap();
    assert_eq!(record.status, "cancelled");
    assert_eq!(record.billing_status, "pending");
    assert_eq!(record.total_cost_usd, Some(0.02));
    assert_eq!(record.actual_total_cost_usd, Some(0.01));
    assert_eq!(
        record.request_metadata.unwrap()["cancelled_request_fee"],
        true
    );
}

#[test]
fn completed_unmetered_session_audit_is_void_without_fabricated_usage() {
    let record = build_upsert_usage_record_from_event(&UsageEvent {
        event_type: UsageEventType::Completed,
        request_id: "req-live-session".to_string(),
        timestamp_ms: 1_700_000_000_000,
        data: UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-live".to_string(),
            status_code: Some(200),
            input_tokens: Some(100),
            output_tokens: Some(20),
            total_tokens: Some(120),
            total_cost_usd: Some(1.25),
            actual_total_cost_usd: Some(1.25),
            request_metadata: Some(serde_json::json!({
                "usage_available": false,
                "websocket_mode": true,
                "websocket_transport": "codex_live_direct",
            })),
            ..UsageEventData::default()
        },
    })
    .expect("record should build");

    assert_eq!(record.status, "completed");
    assert_eq!(record.billing_status, "void");
    assert_eq!(record.input_tokens, None);
    assert_eq!(record.output_tokens, None);
    assert_eq!(record.total_tokens, None);
    assert_eq!(record.total_cost_usd, None);
    assert_eq!(record.actual_total_cost_usd, None);
    assert_eq!(
        record
            .request_metadata
            .as_ref()
            .and_then(|metadata| metadata.get("usage_available"))
            .and_then(serde_json::Value::as_bool),
        Some(false)
    );
}

#[test]
fn completed_authoritative_unpriced_session_is_void_but_keeps_tokens() {
    let record = build_upsert_usage_record_from_event(&UsageEvent {
        event_type: UsageEventType::Completed,
        request_id: "req-realtime-audio".to_string(),
        timestamp_ms: 1_700_000_000_000,
        data: UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-realtime".to_string(),
            status_code: Some(200),
            input_tokens: Some(120),
            output_tokens: Some(40),
            total_tokens: Some(160),
            cache_read_input_tokens: Some(30),
            cache_creation_cost_usd: Some(0.25),
            cache_read_cost_usd: Some(0.1),
            total_cost_usd: Some(1.25),
            actual_total_cost_usd: Some(1.5),
            request_metadata: Some(serde_json::json!({
                "usage_available": true,
                "usage_pricing_available": false,
                "websocket_mode": true,
                "websocket_transport": "openai_realtime",
            })),
            ..UsageEventData::default()
        },
    })
    .expect("record should build");

    assert_eq!(record.status, "completed");
    assert_eq!(record.billing_status, "void");
    assert_eq!(record.input_tokens, Some(120));
    assert_eq!(record.output_tokens, Some(40));
    assert_eq!(record.total_tokens, Some(160));
    assert_eq!(record.cache_read_input_tokens, Some(30));
    assert_eq!(record.cache_creation_cost_usd, None);
    assert_eq!(record.cache_read_cost_usd, None);
    assert_eq!(record.total_cost_usd, None);
    assert_eq!(record.actual_total_cost_usd, None);
    assert_eq!(
        record
            .request_metadata
            .as_ref()
            .and_then(|metadata| metadata.get("usage_pricing_available"))
            .and_then(serde_json::Value::as_bool),
        Some(false)
    );
}

#[test]
fn sanitizes_request_metadata_before_building_upsert_record() {
    let record = build_upsert_usage_record_from_event(&UsageEvent {
        event_type: UsageEventType::Completed,
        request_id: "req-2".to_string(),
        timestamp_ms: 1_700_000_000_000,
        data: UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-5".to_string(),
            request_metadata: Some(serde_json::json!({
                "request_id": "req-2",
                "provider_id": "provider-1",
                "candidate_id": "cand-2",
                "key_name": "upstream-primary",
                "billing_snapshot": { "status": "complete" }
            })),
            ..UsageEventData::default()
        },
    })
    .expect("record should build");

    assert_eq!(record.candidate_id.as_deref(), Some("cand-2"));
    assert_eq!(record.key_name.as_deref(), Some("upstream-primary"));
    assert_eq!(
        record.request_metadata,
        Some(serde_json::json!({
            "billing_snapshot": { "status": "complete" },
            "billing_snapshot_status": "complete"
        }))
    );
}
