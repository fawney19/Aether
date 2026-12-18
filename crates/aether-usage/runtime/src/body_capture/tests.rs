use super::{
    apply_usage_body_capture_policy_to_event, apply_usage_body_capture_policy_to_record,
    build_plan_body_capture_metadata, compact_base64_image_data_urls, sync_usage_body_ref_metadata,
    trim_owned_non_empty_string, truncate_usage_body_string,
    upsert_body_capture_metadata_value_entry,
};
use aether_data_contracts::repository::usage::UsageBodyCaptureState;
use aether_data_contracts::repository::usage::UsageBodyField;
use base64::Engine as _;
use serde_json::{json, Map, Value};

use crate::{
    UsageBodyCapturePolicy, UsageEvent, UsageEventData, UsageEventType, UsageRequestRecordLevel,
};
fn sensitive_oauth_event(api_format: &str) -> UsageEvent {
    UsageEvent::new(
        UsageEventType::Completed,
        "oauth-sensitive-request",
        UsageEventData {
            provider_name: "oauth".to_string(),
            model: "oauth-exchange".to_string(),
            api_format: Some(api_format.to_string()),
            endpoint_api_format: Some(api_format.to_string()),
            request_body: Some(json!({"client_secret":"request-secret"})),
            request_body_ref: Some("usage://oauth/request".to_string()),
            provider_request_body: Some(json!({"refresh_token":"refresh-secret"})),
            provider_request_body_ref: Some("usage://oauth/provider-request".to_string()),
            response_body: Some(json!({
                "access_token":"access-secret",
                "refresh_token":"rotated-refresh-secret"
            })),
            response_body_ref: Some("usage://oauth/response".to_string()),
            client_response_body: Some(json!({"access_token":"client-access-secret"})),
            client_response_body_ref: Some("usage://oauth/client-response".to_string()),
            ..UsageEventData::default()
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn assert_sensitive_bodies_disabled(
    request_body: &Option<Value>,
    request_body_ref: &Option<String>,
    request_body_state: Option<UsageBodyCaptureState>,
    provider_request_body: &Option<Value>,
    provider_request_body_ref: &Option<String>,
    provider_request_body_state: Option<UsageBodyCaptureState>,
    response_body: &Option<Value>,
    response_body_ref: &Option<String>,
    response_body_state: Option<UsageBodyCaptureState>,
    client_response_body: &Option<Value>,
    client_response_body_ref: &Option<String>,
    client_response_body_state: Option<UsageBodyCaptureState>,
    request_metadata: &Option<Value>,
) {
    assert!(request_body.is_none());
    assert!(request_body_ref.is_none());
    assert_eq!(request_body_state, Some(UsageBodyCaptureState::Disabled));
    assert!(provider_request_body.is_none());
    assert!(provider_request_body_ref.is_none());
    assert_eq!(
        provider_request_body_state,
        Some(UsageBodyCaptureState::Disabled)
    );
    assert!(response_body.is_none());
    assert!(response_body_ref.is_none());
    assert_eq!(response_body_state, Some(UsageBodyCaptureState::Disabled));
    assert!(client_response_body.is_none());
    assert!(client_response_body_ref.is_none());
    assert_eq!(
        client_response_body_state,
        Some(UsageBodyCaptureState::Disabled)
    );
    let body_capture = request_metadata
        .as_ref()
        .and_then(|metadata| metadata.get("body_capture"))
        .and_then(Value::as_object)
        .expect("body capture metadata should exist");
    for field in ["request", "provider_request", "response", "client_response"] {
        assert_eq!(
            body_capture
                .get(field)
                .and_then(|entry| entry.get("reason"))
                .and_then(Value::as_str),
            Some("sensitive_oauth_exchange")
        );
    }
}

#[test]
fn build_plan_body_capture_metadata_returns_none_without_base64_body() {
    assert!(build_plan_body_capture_metadata(None).is_none());
}

#[test]
fn full_policy_never_captures_sensitive_oauth_event_bodies() {
    let mut event = sensitive_oauth_event("oauth:exchange");

    apply_usage_body_capture_policy_to_event(
        UsageBodyCapturePolicy {
            record_level: UsageRequestRecordLevel::Full,
            ..UsageBodyCapturePolicy::default()
        },
        &mut event,
    );

    assert_sensitive_bodies_disabled(
        &event.data.request_body,
        &event.data.request_body_ref,
        event.data.request_body_state,
        &event.data.provider_request_body,
        &event.data.provider_request_body_ref,
        event.data.provider_request_body_state,
        &event.data.response_body,
        &event.data.response_body_ref,
        event.data.response_body_state,
        &event.data.client_response_body,
        &event.data.client_response_body_ref,
        event.data.client_response_body_state,
        &event.data.request_metadata,
    );
}

#[test]
fn full_policy_never_captures_sensitive_oauth_record_bodies() {
    let event = sensitive_oauth_event("provider_oauth:exchange");
    let mut record = crate::record::build_upsert_usage_record_from_event(&event)
        .expect("usage record should build");

    apply_usage_body_capture_policy_to_record(
        UsageBodyCapturePolicy {
            record_level: UsageRequestRecordLevel::Full,
            ..UsageBodyCapturePolicy::default()
        },
        &mut record,
    );

    assert_sensitive_bodies_disabled(
        &record.request_body,
        &record.request_body_ref,
        record.request_body_state,
        &record.provider_request_body,
        &record.provider_request_body_ref,
        record.provider_request_body_state,
        &record.response_body,
        &record.response_body_ref,
        record.response_body_state,
        &record.client_response_body,
        &record.client_response_body_ref,
        record.client_response_body_state,
        &record.request_metadata,
    );
}

#[test]
fn full_policy_never_captures_refresh_or_service_account_token_bodies() {
    for api_format in [
        "provider_oauth:local_refresh",
        "vertex_ai:service_account_token",
    ] {
        let mut event = sensitive_oauth_event(api_format);

        apply_usage_body_capture_policy_to_event(
            UsageBodyCapturePolicy {
                record_level: UsageRequestRecordLevel::Full,
                ..UsageBodyCapturePolicy::default()
            },
            &mut event,
        );

        assert_sensitive_bodies_disabled(
            &event.data.request_body,
            &event.data.request_body_ref,
            event.data.request_body_state,
            &event.data.provider_request_body,
            &event.data.provider_request_body_ref,
            event.data.provider_request_body_state,
            &event.data.response_body,
            &event.data.response_body_ref,
            event.data.response_body_state,
            &event.data.client_response_body,
            &event.data.client_response_body_ref,
            event.data.client_response_body_state,
            &event.data.request_metadata,
        );
    }
}

#[test]
fn trim_owned_non_empty_string_preserves_clean_values_and_drops_blank_ones() {
    assert_eq!(
        trim_owned_non_empty_string("blob://body-ref-1".to_string()),
        Some("blob://body-ref-1".to_string()),
    );
    assert_eq!(
        trim_owned_non_empty_string("  blob://body-ref-1  ".to_string()),
        Some("blob://body-ref-1".to_string()),
    );
    assert_eq!(trim_owned_non_empty_string("   ".to_string()), None);
}

#[test]
fn upsert_body_capture_metadata_value_entry_ignores_none_state() {
    let mut metadata = Some(Value::Object(Map::<String, Value>::new()));
    upsert_body_capture_metadata_value_entry(&mut metadata, "response", None, None, None, None);
    assert_eq!(metadata, Some(Value::Object(Map::new())));
}

#[test]
fn upsert_body_capture_metadata_value_entry_preserves_existing_metadata_fields() {
    let mut metadata = Some(Value::Object(Map::from_iter([(
        "request_body_ref".to_string(),
        Value::String("blob://body-ref-1".to_string()),
    )])));

    upsert_body_capture_metadata_value_entry(
        &mut metadata,
        "response",
        Some(UsageBodyCaptureState::Reference),
        None,
        None,
        None,
    );

    assert_eq!(
        metadata,
        Some(Value::Object(Map::from_iter([
            (
                "request_body_ref".to_string(),
                Value::String("blob://body-ref-1".to_string()),
            ),
            (
                "body_capture".to_string(),
                Value::Object(Map::from_iter([(
                    "response".to_string(),
                    Value::Object(Map::from_iter([(
                        "state".to_string(),
                        Value::String("reference".to_string()),
                    )])),
                )])),
            ),
        ]))),
    );
}

#[test]
fn sync_usage_body_ref_metadata_clears_empty_metadata_object() {
    let mut metadata = Some(Value::Object(Map::from_iter([(
        "request_body_ref".to_string(),
        Value::String("blob://body-ref-1".to_string()),
    )])));

    sync_usage_body_ref_metadata(&mut metadata, UsageBodyField::RequestBody, None);

    assert!(metadata.is_none());
}

#[test]
fn sync_usage_body_ref_metadata_preserves_existing_ref_value() {
    let mut metadata = Some(Value::Object(Map::from_iter([(
        "request_body_ref".to_string(),
        Value::String("blob://body-ref-1".to_string()),
    )])));

    sync_usage_body_ref_metadata(
        &mut metadata,
        UsageBodyField::RequestBody,
        Some("blob://body-ref-1"),
    );

    assert_eq!(
        metadata,
        Some(Value::Object(Map::from_iter([(
            "request_body_ref".to_string(),
            Value::String("blob://body-ref-1".to_string()),
        )]))),
    );
}

#[test]
fn truncate_usage_body_string_respects_json_byte_limit() {
    let limit = 32usize;
    let truncated = truncate_usage_body_string("x".repeat(256).as_str(), limit);

    assert!(truncated.ends_with("...[truncated]"));
    assert!(serde_json::to_vec(&truncated)
        .ok()
        .is_some_and(|bytes| bytes.len() <= limit));
}

#[test]
fn compact_base64_images_replaces_nested_data_urls_with_size_placeholders() {
    let mut body = json!({
        "messages": [{
            "role": "user",
            "content": [
                {
                    "type": "input_image",
                    "image_url": "data:image/png;base64,aGVsbG8="
                },
                {
                    "type": "input_text",
                    "text": "preview: data:image/jpeg;base64,d29ybGQ= end"
                }
            ]
        }],
        "remote_image": "https://example.com/image.png",
        "other_data_url": "data:text/plain;base64,aGVsbG8="
    });

    let compacted_count = compact_base64_image_data_urls(&mut body);

    assert_eq!(compacted_count, 2);
    assert_eq!(
        body["messages"][0]["content"][0]["image_url"],
        "<base64 image omitted; original size: 5 B>"
    );
    assert_eq!(
        body["messages"][0]["content"][1]["text"],
        "preview: <base64 image omitted; original size: 5 B> end"
    );
    assert_eq!(body["remote_image"], "https://example.com/image.png");
    assert_eq!(body["other_data_url"], "data:text/plain;base64,aGVsbG8=");
}

#[test]
fn body_capture_policy_compacts_images_before_enforcing_the_size_limit() {
    let encoded_image = base64::engine::general_purpose::STANDARD.encode(vec![0u8; 1536]);
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "req-compact-images",
        UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-image".to_string(),
            request_body: Some(json!({
                "input": [{
                    "type": "input_image",
                    "image_url": format!("data:image/png;base64,{encoded_image}")
                }]
            })),
            response_body: Some(json!({"status": "ok"})),
            ..UsageEventData::default()
        },
    );

    apply_usage_body_capture_policy_to_event(
        UsageBodyCapturePolicy {
            record_level: UsageRequestRecordLevel::Full,
            compact_base64_images: true,
            max_body_bytes: Some(1024),
        },
        &mut event,
    );

    assert_eq!(
        event.data.request_body_state,
        Some(UsageBodyCaptureState::Truncated)
    );
    assert_eq!(
        event.data.request_body.as_ref().unwrap()["input"][0]["image_url"],
        "<base64 image omitted; original size: 1.50 KiB>"
    );
    assert_eq!(
        event.data.response_body_state,
        Some(UsageBodyCaptureState::Inline)
    );
    let request_capture = &event.data.request_metadata.as_ref().unwrap()["body_capture"]["request"];
    assert_eq!(request_capture["reason"], "base64_image_data_url_compacted");
    assert!(
        request_capture["source_bytes"].as_u64().unwrap()
            > request_capture["stored_bytes"].as_u64().unwrap()
    );
}

#[test]
fn body_capture_policy_replaces_oversized_json_with_truncation_metadata() {
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "req-body-limit",
        UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-5".to_string(),
            request_body: Some(json!({"prompt": "x".repeat(2048)})),
            ..UsageEventData::default()
        },
    );

    apply_usage_body_capture_policy_to_event(
        UsageBodyCapturePolicy {
            record_level: UsageRequestRecordLevel::Full,
            compact_base64_images: false,
            max_body_bytes: Some(1024),
        },
        &mut event,
    );

    assert_eq!(
        event.data.request_body_state,
        Some(UsageBodyCaptureState::Truncated)
    );
    assert_eq!(
        event.data.request_body.as_ref().unwrap()["reason"],
        "body_capture_limit_exceeded"
    );
    assert_eq!(
        event.data.request_metadata.as_ref().unwrap()["body_capture"]["request"]["source_bytes"],
        2061
    );
}

#[test]
fn event_capture_budget_basic_policy_needs_no_diagnostic_allocation() {
    use crate::event_capture_budget::EventCaptureMemoryBudget;
    use std::sync::Arc;

    let mut event = UsageEvent::new(
        UsageEventType::Failed,
        "capture-budget-request",
        UsageEventData {
            provider_name: "provider".to_string(),
            model: "model".to_string(),
            total_tokens: Some(600),
            response_body: Some(json!({"diagnostic": "payload"})),
            response_body_state: Some(UsageBodyCaptureState::Inline),
            ..Default::default()
        },
    );
    let budget = Arc::new(EventCaptureMemoryBudget::new(0));
    apply_usage_body_capture_policy_to_event(UsageBodyCapturePolicy::default(), &mut event);
    event.data.apply_capture_memory_budget(Arc::clone(&budget));
    assert_eq!(
        event.data.response_body_state,
        Some(UsageBodyCaptureState::Disabled)
    );
    assert_eq!(event.data.total_tokens, Some(600));
    assert_eq!(budget.retained_bytes(), 0);
    assert_eq!(budget.downgraded_total(), 0);
}

#[test]
fn final_provider_request_tier_survives_basic_body_capture_as_derived_metadata() {
    use crate::request_metadata::{
        attach_client_request_body_metadata, attach_provider_request_body_metadata,
    };
    let request_body = json!({
        "model": "gpt-5",
        "reasoning": { "effort": "xhigh" }
    });
    let provider_request_body = json!({
        "model": "gpt-5",
        "reasoning": { "effort": "max" },
        "service_tier": "priority"
    });
    let request_metadata = attach_client_request_body_metadata(None, Some(&request_body));
    let request_metadata = attach_provider_request_body_metadata(
        request_metadata,
        Some("openai:responses"),
        Some("gpt-5"),
        Some("gpt-5"),
        Some(&provider_request_body),
    );
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "req-final-provider-tier",
        UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-5".to_string(),
            request_body: Some(request_body),
            provider_request_body: Some(provider_request_body),
            request_metadata,
            ..UsageEventData::default()
        },
    );

    apply_usage_body_capture_policy_to_event(
        UsageBodyCapturePolicy {
            record_level: UsageRequestRecordLevel::Basic,
            ..UsageBodyCapturePolicy::default()
        },
        &mut event,
    );

    assert_eq!(event.data.request_body, None);
    assert_eq!(event.data.provider_request_body, None);
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|metadata| metadata.get("requested_reasoning_effort")),
        Some(&json!("xhigh"))
    );
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|metadata| metadata.get("provider_reasoning_effort")),
        Some(&json!("max"))
    );
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|metadata| metadata.get("provider_service_tier")),
        Some(&json!("priority"))
    );
}
