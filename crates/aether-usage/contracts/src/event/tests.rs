use std::collections::BTreeMap;
use std::sync::Arc;

use crate::facts::UsageBodyCaptureState;
use aether_data_types::DataLayerError;
use serde_json::json;

use crate::build_upsert_usage_record_from_event;
use crate::event_capture_budget::EventCaptureMemoryBudget;

use super::{UsageEvent, UsageEventData, UsageEventType};

fn captured_event() -> UsageEvent {
    UsageEvent {
        event_type: UsageEventType::Failed,
        request_id: "capture-budget-request".to_string(),
        timestamp_ms: 123_456,
        data: UsageEventData {
            provider_name: "provider".to_string(),
            model: "model".to_string(),
            input_tokens: Some(100),
            output_tokens: Some(500),
            total_tokens: Some(600),
            cache_read_input_tokens: Some(0),
            cache_creation_input_tokens: Some(25),
            actual_total_cost_usd: Some(1.25),
            status_code: Some(502),
            error_category: Some("upstream_error".to_string()),
            error_message: Some("upstream failed".to_string()),
            request_body: Some(json!({"messages": [{"content": "request"}]})),
            provider_request_body: Some(json!({"input": "upstream request"})),
            response_body: Some(json!({"usage": {"input_tokens": 100, "output_tokens": 500}})),
            client_response_body: Some(json!({"error": "client response"})),
            request_body_state: Some(UsageBodyCaptureState::Inline),
            provider_request_body_state: Some(UsageBodyCaptureState::Inline),
            response_body_state: Some(UsageBodyCaptureState::Inline),
            client_response_body_state: Some(UsageBodyCaptureState::Inline),
            request_metadata: Some(json!({
                "requested_reasoning_effort": "high",
                "provider_reasoning_effort": "medium",
                "provider_service_tier": "priority",
                "provider_actual_service_tier": "default",
                "provider_cache_ttl_minutes": 60,
                "plan_usage_reservation_token": "550e8400-e29b-41d4-a716-446655440000",
                "body_capture": {"response": {"state": "inline", "source_bytes": 1000}}
            })),
            ..UsageEventData::default()
        },
    }
}

#[test]
fn event_capture_budget_zero_preserves_billing_refs_and_database_truncation() {
    let budget = Arc::new(EventCaptureMemoryBudget::new(0));
    let mut event = captured_event();
    event.data.request_body_ref = Some("usage://capture-budget-request/request_body".to_string());
    event.data.response_body_ref = Some("usage://capture-budget-request/response_body".to_string());
    event.data.apply_capture_memory_budget(Arc::clone(&budget));
    assert!(event.data.request_body.is_none());
    assert!(event.data.provider_request_body.is_none());
    assert!(event.data.response_body.is_none());
    assert!(event.data.client_response_body.is_none());
    let capture_metadata = event
        .data
        .request_metadata
        .as_ref()
        .expect("capture metadata");
    assert_eq!(
        capture_metadata["body_capture"]["response"]["source_bytes"],
        1000
    );
    assert_eq!(
        capture_metadata["body_capture"]["response"]["stored_bytes"],
        0
    );
    assert_eq!(
        capture_metadata["body_capture"]["response"]["reason"],
        "usage_event_memory_budget_exceeded"
    );
    let record = build_upsert_usage_record_from_event(&event).expect("record mapping");
    assert_eq!(record.status, "failed");
    assert_eq!(record.input_tokens, Some(100));
    assert_eq!(record.output_tokens, Some(500));
    assert_eq!(record.cache_read_input_tokens, Some(0));
    assert_eq!(record.cache_creation_input_tokens, Some(25));
    assert_eq!(record.actual_total_cost_usd, Some(1.25));
    assert_eq!(record.error_category.as_deref(), Some("upstream_error"));
    assert_eq!(record.request_body_ref, event.data.request_body_ref);
    assert_eq!(record.response_body_ref, event.data.response_body_ref);
    for state in [
        record.request_body_state,
        record.provider_request_body_state,
        record.response_body_state,
        record.client_response_body_state,
    ] {
        assert_eq!(state, Some(UsageBodyCaptureState::Truncated));
    }
    let metadata = record.request_metadata.expect("preserved metadata");
    assert_eq!(metadata["provider_service_tier"], "priority");
    assert_eq!(metadata["provider_actual_service_tier"], "default");
    assert_eq!(metadata["provider_cache_ttl_minutes"], 60);
    assert_eq!(
        metadata["plan_usage_reservation_token"],
        "550e8400-e29b-41d4-a716-446655440000"
    );
    // Persistence projects billing metadata; capture state remains in typed columns.
    assert!(metadata.get("body_capture").is_none());
    assert_eq!(budget.retained_bytes(), 0);
    assert_eq!(budget.downgraded_total(), 1);
}

#[test]
fn event_capture_budget_clone_reserves_each_copy_before_cloning_bodies() {
    let mut event = captured_event();
    let weight = event.data.capture_heap_estimate();
    let budget = Arc::new(EventCaptureMemoryBudget::new(weight * 2));
    event.data.apply_capture_memory_budget(Arc::clone(&budget));
    let copy = event.clone();
    assert_eq!(copy, event);
    assert_eq!(budget.retained_bytes(), weight * 2);
    let downgraded = event.clone();
    assert!(event.data.response_body.is_some());
    assert!(copy.data.response_body.is_some());
    assert!(downgraded.data.response_body.is_none());
    assert_eq!(
        downgraded.data.response_body_state,
        Some(UsageBodyCaptureState::Truncated)
    );
    assert_eq!(downgraded.data.total_tokens, event.data.total_tokens);
    assert_eq!(downgraded.timestamp_ms, event.timestamp_ms);
    assert_eq!(downgraded.event_type, event.event_type);
    assert_eq!(budget.retained_bytes(), weight * 2);
    drop(copy);
    assert_eq!(budget.retained_bytes(), weight);
    drop((event, downgraded));
    assert_eq!(budget.retained_bytes(), 0);
}

#[test]
fn event_capture_budget_serialization_borrows_bodies_without_charging_a_clone() {
    let mut event = captured_event();
    let weight = event.data.capture_heap_estimate();
    let budget = Arc::new(EventCaptureMemoryBudget::new(weight));
    crate::capture::prepare_event_capture_memory(&mut event, Arc::clone(&budget));
    let decoded_budget = Arc::new(EventCaptureMemoryBudget::new(usize::MAX));
    for _ in 0..3 {
        let fields = event.to_stream_fields().expect("wire serialization");
        assert!(!fields["payload"].contains("capture_retention"));
        let decoded = UsageEvent::from_stream_fields_with_capture_budget(
            &fields,
            Arc::clone(&decoded_budget),
        )
        .expect("wire decode");
        assert_eq!(decoded, event);
        assert_eq!(budget.retained_bytes(), weight);
        assert!(decoded_budget.retained_bytes() > 0);
        drop(decoded);
        assert_eq!(decoded_budget.retained_bytes(), 0);
    }
    assert_eq!(budget.downgraded_total(), 0);
    drop(event);
    assert_eq!(budget.retained_bytes(), 0);
}

#[test]
fn from_stream_fields_legacy_body_budget_preserves_billing_and_request_facts() {
    let mut event = captured_event();
    event.data.model = "gpt-5.6-sol".to_string();
    event.data.endpoint_api_format = Some("openai:responses".to_string());
    event.data.request_body = Some(json!({"reasoning": {"effort": "high"}}));
    event.data.provider_request_body = Some(json!({
        "model": "gpt-5.6-sol", "reasoning": {"effort": "medium"},
        "service_tier": "priority"
    }));
    event.data.response_body = Some(json!({"service_tier": "Default"}));
    event.data.request_body_state = None;
    event.data.provider_request_body_state = None;
    event.data.response_body_state = None;
    event.data.client_response_body_state = None;
    event.data.cache_creation_ephemeral_5m_input_tokens = Some(0);
    event.data.cache_creation_ephemeral_1h_input_tokens = Some(25);
    event.data.cache_read_cost_usd = Some(0.0);
    event.data.request_body_ref = Some("usage://legacy/request".to_string());
    event.data.request_metadata = Some(json!({
        "plan_usage_reservation_token": "550e8400-e29b-41d4-a716-446655440000"
    }));
    let fields = event.to_stream_fields().expect("legacy wire serialization");
    assert!(!fields["payload"].contains("request_body_state"));
    let budget = Arc::new(EventCaptureMemoryBudget::new(0));
    let decoded = UsageEvent::from_stream_fields_with_capture_budget(&fields, Arc::clone(&budget))
        .expect("legacy wire decode");

    assert_eq!(decoded.event_type, UsageEventType::Failed);
    assert_eq!(decoded.request_id, event.request_id);
    assert_eq!(decoded.timestamp_ms, event.timestamp_ms);
    assert_eq!(decoded.data.input_tokens, Some(100));
    assert_eq!(decoded.data.output_tokens, Some(500));
    assert_eq!(decoded.data.total_tokens, Some(600));
    assert_eq!(decoded.data.cache_creation_input_tokens, Some(25));
    assert_eq!(
        decoded.data.cache_creation_ephemeral_5m_input_tokens,
        Some(0)
    );
    assert_eq!(
        decoded.data.cache_creation_ephemeral_1h_input_tokens,
        Some(25)
    );
    assert_eq!(decoded.data.cache_read_input_tokens, Some(0));
    assert_eq!(decoded.data.cache_read_cost_usd, Some(0.0));
    assert_eq!(decoded.data.actual_total_cost_usd, Some(1.25));
    assert_eq!(decoded.data.status_code, Some(502));
    assert_eq!(
        decoded.data.error_category.as_deref(),
        Some("upstream_error")
    );
    assert_eq!(decoded.data.request_body_ref, event.data.request_body_ref);
    assert!(decoded.data.request_body.is_none());
    assert!(decoded.data.provider_request_body.is_none());
    assert!(decoded.data.response_body.is_none());
    assert!(decoded.data.client_response_body.is_none());
    for state in [
        decoded.data.request_body_state,
        decoded.data.provider_request_body_state,
        decoded.data.response_body_state,
        decoded.data.client_response_body_state,
    ] {
        assert_eq!(state, Some(UsageBodyCaptureState::Truncated));
    }
    let metadata = decoded
        .data
        .request_metadata
        .as_ref()
        .expect("preserved facts");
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
    assert_eq!(budget.downgraded_total(), 1);
}

#[test]
fn from_stream_fields_reconstructed_lease_also_bounds_recorder_clones() {
    let fields = captured_event()
        .to_stream_fields()
        .expect("wire serialization");
    let probe_budget = Arc::new(EventCaptureMemoryBudget::new(usize::MAX));
    let probe =
        UsageEvent::from_stream_fields_with_capture_budget(&fields, Arc::clone(&probe_budget))
            .expect("estimate decoded allocation");
    let weight = probe_budget.retained_bytes();
    assert!(weight > 0);
    drop(probe);
    assert_eq!(probe_budget.retained_bytes(), 0);

    let budget = Arc::new(EventCaptureMemoryBudget::new(weight * 2));
    let event = UsageEvent::from_stream_fields_with_capture_budget(&fields, Arc::clone(&budget))
        .expect("wire decode");
    let recorder_copy = event.clone();
    assert!(recorder_copy.data.response_body.is_some());
    assert_eq!(budget.retained_bytes(), weight * 2);
    let omitted_copy = event.clone();
    assert!(omitted_copy.data.response_body.is_none());
    assert_eq!(omitted_copy.data.total_tokens, Some(600));
    assert_eq!(omitted_copy.data.cache_read_input_tokens, Some(0));
    assert_eq!(budget.retained_bytes(), weight * 2);
    drop(event);
    assert_eq!(budget.retained_bytes(), weight);
    drop((recorder_copy, omitted_copy));
    assert_eq!(budget.retained_bytes(), 0);
}

fn assert_typed_body_clear_is_preserved(event: &UsageEvent, state: UsageBodyCaptureState) {
    for (body, reference, actual_state) in [
        (
            &event.data.request_body,
            &event.data.request_body_ref,
            event.data.request_body_state,
        ),
        (
            &event.data.provider_request_body,
            &event.data.provider_request_body_ref,
            event.data.provider_request_body_state,
        ),
        (
            &event.data.response_body,
            &event.data.response_body_ref,
            event.data.response_body_state,
        ),
        (
            &event.data.client_response_body,
            &event.data.client_response_body_ref,
            event.data.client_response_body_state,
        ),
    ] {
        assert!(body.is_none());
        assert_eq!(actual_state, Some(state));
        assert_eq!(reference.as_deref(), Some("usage://stale/reference"));
    }
    assert!(event
        .data
        .request_metadata
        .as_ref()
        .and_then(|value| value.get("body_capture"))
        .is_none());
}

#[test]
fn from_stream_fields_and_clone_budget_preserve_typed_clear_with_residual_bodies() {
    for state in [
        UsageBodyCaptureState::None,
        UsageBodyCaptureState::Disabled,
        UsageBodyCaptureState::Unavailable,
    ] {
        let mut source = captured_event();
        source.data.request_metadata = None;
        source.data.request_body_state = Some(state);
        source.data.provider_request_body_state = Some(state);
        source.data.response_body_state = Some(state);
        source.data.client_response_body_state = Some(state);
        source.data.request_body_ref = Some("usage://stale/reference".to_string());
        source.data.provider_request_body_ref = Some("usage://stale/reference".to_string());
        source.data.response_body_ref = Some("usage://stale/reference".to_string());
        source.data.client_response_body_ref = Some("usage://stale/reference".to_string());
        let fields = source.to_stream_fields().expect("wire serialization");
        let decoded_budget = Arc::new(EventCaptureMemoryBudget::new(0));
        let decoded = UsageEvent::from_stream_fields_with_capture_budget(
            &fields,
            Arc::clone(&decoded_budget),
        )
        .expect("wire decode");
        assert_typed_body_clear_is_preserved(&decoded, state);
        assert_eq!(decoded_budget.retained_bytes(), 0);

        let clone_budget = Arc::new(EventCaptureMemoryBudget::new(
            source.data.capture_heap_estimate(),
        ));
        crate::capture::prepare_event_capture_memory(&mut source, Arc::clone(&clone_budget));
        let cloned = source.clone();
        assert_typed_body_clear_is_preserved(&cloned, state);
        assert!(source.data.request_body.is_some());
        assert_eq!(clone_budget.downgraded_total(), 1);
        drop(source);
        assert_eq!(clone_budget.retained_bytes(), 0);
    }
}

#[test]
fn from_stream_fields_legacy_metadata_only_facts_survive_before_billing() {
    for limit in [0, 8192] {
        for include_response in [false, true] {
            let mut source = legacy_metadata_only_event();
            if include_response {
                source.data.response_body = Some(json!({"result": "response capture"}));
            }
            let fields = source
                .to_stream_fields()
                .expect("legacy wire serialization");
            let budget = Arc::new(EventCaptureMemoryBudget::new(limit));
            let decoded =
                UsageEvent::from_stream_fields_with_capture_budget(&fields, Arc::clone(&budget))
                    .expect("legacy wire decode");
            // The worker enriches this clone before DTO conversion. Missing legacy bodies
            // must not erase a previously derived TTL or turn an explicit zero into unknown.
            let billing_event = decoded.clone();
            let metadata = billing_event
                .data
                .request_metadata
                .as_ref()
                .expect("legacy facts");
            assert_eq!(metadata["requested_reasoning_effort"], "high");
            assert_eq!(metadata["provider_reasoning_effort"], "medium");
            assert_eq!(metadata["provider_service_tier"], "priority");
            assert_eq!(metadata["provider_actual_service_tier"], "default");
            assert_eq!(metadata["provider_cache_ttl_minutes"], 60);
            assert_eq!(billing_event.data.input_tokens, Some(0));
            assert_eq!(billing_event.data.output_tokens, Some(0));
            assert_eq!(billing_event.data.total_tokens, Some(0));
            assert_eq!(billing_event.data.cache_read_input_tokens, Some(0));
            assert_eq!(billing_event.data.cache_creation_input_tokens, Some(0));
            assert_eq!(billing_event.data.actual_total_cost_usd, Some(0.0));
            assert_eq!(billing_event.data.request_body_state, None);
            assert_eq!(billing_event.data.provider_request_body_state, None);
            drop((billing_event, decoded));
            assert_eq!(budget.retained_bytes(), 0);
        }
    }
}

#[test]
fn from_stream_fields_typed_none_still_clears_metadata_only_request_facts() {
    for limit in [0, 8192] {
        let mut source = legacy_metadata_only_event();
        source.data.request_body_state = Some(UsageBodyCaptureState::None);
        source.data.provider_request_body_state = Some(UsageBodyCaptureState::None);
        let fields = source.to_stream_fields().expect("wire serialization");
        let budget = Arc::new(EventCaptureMemoryBudget::new(limit));
        let decoded =
            UsageEvent::from_stream_fields_with_capture_budget(&fields, Arc::clone(&budget))
                .expect("wire decode");
        let metadata = decoded
            .data
            .request_metadata
            .as_ref()
            .expect("response facts remain");
        for key in [
            "requested_reasoning_effort",
            "provider_reasoning_effort",
            "provider_service_tier",
            "provider_cache_ttl_minutes",
        ] {
            assert!(metadata.get(key).is_none(), "typed none must clear {key}");
        }
        assert_eq!(metadata["provider_actual_service_tier"], "default");
        assert_eq!(
            decoded.data.request_body_state,
            Some(UsageBodyCaptureState::None)
        );
        assert_eq!(
            decoded.data.provider_request_body_state,
            Some(UsageBodyCaptureState::None)
        );
        assert_eq!(decoded.data.cache_read_input_tokens, Some(0));
        assert_eq!(budget.retained_bytes(), 0);
        assert_eq!(budget.downgraded_total(), 0);
    }
}

fn legacy_metadata_only_event() -> UsageEvent {
    UsageEvent::new(
        UsageEventType::Completed,
        "legacy-metadata-only",
        UsageEventData {
            provider_name: "openai".to_string(),
            model: "gpt-5.6-sol".to_string(),
            endpoint_api_format: Some("openai:responses".to_string()),
            input_tokens: Some(0),
            output_tokens: Some(0),
            total_tokens: Some(0),
            cache_read_input_tokens: Some(0),
            cache_creation_input_tokens: Some(0),
            actual_total_cost_usd: Some(0.0),
            request_metadata: Some(json!({
                "requested_reasoning_effort": "high",
                "provider_reasoning_effort": "medium",
                "provider_service_tier": "priority",
                "provider_actual_service_tier": "default",
                "provider_cache_ttl_minutes": 60
            })),
            ..UsageEventData::default()
        },
    )
}

#[test]
fn from_stream_fields_body_omission_keeps_unknown_usage_unknown() {
    let budget = Arc::new(EventCaptureMemoryBudget::new(0));
    for event_type in [
        UsageEventType::Completed,
        UsageEventType::Failed,
        UsageEventType::Cancelled,
    ] {
        let event = UsageEvent::new(
            event_type,
            "usage-unavailable",
            UsageEventData {
                provider_name: "openai".to_string(),
                model: "gpt-5".to_string(),
                response_body: Some(json!({"error": "usage unavailable"})),
                request_metadata: Some(json!({
                    "usage_available": false,
                    "usage_pricing_available": false
                })),
                ..UsageEventData::default()
            },
        );
        let fields = event.to_stream_fields().expect("wire serialization");
        let decoded =
            UsageEvent::from_stream_fields_with_capture_budget(&fields, Arc::clone(&budget))
                .expect("wire decode");
        assert_eq!(decoded.event_type, event_type);
        assert_eq!(decoded.data.input_tokens, None);
        assert_eq!(decoded.data.output_tokens, None);
        assert_eq!(decoded.data.total_tokens, None);
        assert_eq!(decoded.data.cache_read_input_tokens, None);
        assert_eq!(decoded.data.cache_creation_input_tokens, None);
        assert_eq!(decoded.data.actual_total_cost_usd, None);
        assert_eq!(
            decoded.data.request_metadata.as_ref().expect("metadata")["usage_available"],
            false
        );
        assert_eq!(
            decoded.data.request_metadata.as_ref().expect("metadata")["usage_pricing_available"],
            false
        );
        assert_eq!(
            decoded.data.response_body_state,
            Some(UsageBodyCaptureState::Truncated)
        );
    }
    assert_eq!(budget.retained_bytes(), 0);
    assert_eq!(budget.downgraded_total(), 3);
}

#[test]
fn from_stream_fields_invalid_envelopes_do_not_reserve_capture_memory() {
    let budget = Arc::new(EventCaptureMemoryBudget::new(1024));
    let mut unsupported = captured_event()
        .to_stream_fields()
        .expect("wire serialization");
    let mut payload: serde_json::Value =
        serde_json::from_str(&unsupported["payload"]).expect("json");
    payload["v"] = json!(99);
    unsupported.insert("payload".to_string(), payload.to_string());
    for fields in [
        BTreeMap::new(),
        BTreeMap::from([("payload".to_string(), "not json".to_string())]),
        unsupported,
    ] {
        assert!(matches!(
            UsageEvent::from_stream_fields_with_capture_budget(&fields, Arc::clone(&budget)),
            Err(DataLayerError::UnexpectedValue(_))
        ));
        assert_eq!(budget.retained_bytes(), 0);
        assert_eq!(budget.downgraded_total(), 0);
    }
}

#[test]
fn usage_event_round_trips_through_stream_fields() {
    let event = UsageEvent::new(
        UsageEventType::Completed,
        "req-1",
        UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-5".to_string(),
            input_tokens: Some(10),
            output_tokens: Some(20),
            ..UsageEventData::default()
        },
    );

    let fields = event.to_stream_fields().expect("event should serialize");
    let parsed = UsageEvent::from_stream_fields(&fields).expect("event should parse");

    assert_eq!(parsed.request_id, "req-1");
    assert_eq!(parsed.event_type, UsageEventType::Completed);
    assert_eq!(parsed.data.total_tokens, None);
    assert_eq!(parsed.data.output_tokens, Some(20));
}

#[test]
fn v1_queue_payload_preserves_customer_and_provider_costs_across_the_contract_move() {
    // No serializer from this crate constructs the fixture. A deployed worker may
    // have to drain jobs written by an older producer during a rolling upgrade.
    let payload = r#"{"v":1,"type":"completed","request_id":"req-v1","timestamp_ms":1700000000123,"data":{"user_id":"user-v1","provider_name":"upstream","model":"model-a","input_tokens":1234,"output_tokens":56,"total_cost_usd":0.00000001,"actual_total_cost_usd":0.00000002}}"#;
    let fields = BTreeMap::from([("payload".to_string(), payload.to_string())]);
    let event = UsageEvent::from_stream_fields(&fields).unwrap();
    assert_eq!(event.event_type, UsageEventType::Completed);
    let record = build_upsert_usage_record_from_event(&event).unwrap();
    assert_eq!(record.request_id, "req-v1");
    assert_eq!(record.user_id.as_deref(), Some("user-v1"));
    assert_eq!(
        (record.input_tokens, record.output_tokens),
        (Some(1234), Some(56))
    );
    assert_eq!(record.total_cost_usd, Some(0.00000001));
    assert_eq!(record.actual_total_cost_usd, Some(0.00000002));
    let original: serde_json::Value = serde_json::from_str(payload).unwrap();
    let encoded: serde_json::Value =
        serde_json::from_str(&event.to_stream_fields().unwrap()["payload"]).unwrap();
    for key in ["v", "type", "request_id", "timestamp_ms"] {
        assert_eq!(original[key], encoded[key]);
    }
    for (key, value) in original["data"].as_object().unwrap() {
        assert_eq!(*value, encoded["data"][key]);
    }
}
