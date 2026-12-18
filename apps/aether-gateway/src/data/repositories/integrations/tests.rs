use aether_billing::enrich_usage_event_with_billing;
use aether_usage_runtime::UsageRuntimeAccess;
use serde_json::{json, Value};

use super::GatewayDataState;
use crate::usage::{UsageEvent, UsageEventData, UsageEventType, UsageRequestRecordLevel};

#[tokio::test]
async fn enriches_completed_usage_event_with_billing_snapshot() {
    let state = GatewayDataState::with_billing_reader_for_tests(
            std::sync::Arc::new(
                aether_data_runtime::repository::billing::InMemoryBillingReadRepository::seed(vec![
                    aether_data_contracts::repository::billing::StoredBillingModelContext::new(
                        "provider-1".to_string(),
                        Some("pay_as_you_go".to_string()),
                        Some("key-1".to_string()),
                        Some(serde_json::json!({"openai:chat": 0.5})),
                        Some(60),
                        "global-model-1".to_string(),
                        "gpt-5".to_string(),
                        None,
                        Some(0.02),
                        Some(serde_json::json!({"tiers":[{"up_to":null,"input_price_per_1m":3.0,"output_price_per_1m":15.0,"cache_creation_price_per_1m":3.75,"cache_read_price_per_1m":0.30}]})),
                        Some("model-1".to_string()),
                        Some("gpt-5-upstream".to_string()),
                        None,
                        None,
                        None,
                    )
                    .expect("billing context should build"),
                ]),
            ),
        );
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "req-billing-1",
        UsageEventData {
            provider_name: "OpenAI".to_string(),
            model: "gpt-5".to_string(),
            provider_id: Some("provider-1".to_string()),
            provider_api_key_id: Some("key-1".to_string()),
            request_type: Some("chat".to_string()),
            api_format: Some("openai:chat".to_string()),
            endpoint_api_format: Some("openai:chat".to_string()),
            input_tokens: Some(1_000),
            output_tokens: Some(500),
            cache_read_input_tokens: Some(100),
            status_code: Some(200),
            ..UsageEventData::default()
        },
    );

    enrich_usage_event_with_billing(&state, &mut event)
        .await
        .expect("billing should succeed");

    assert!(event.data.total_cost_usd.unwrap_or_default() > 0.0);
    assert!(event.data.actual_total_cost_usd.unwrap_or_default() > 0.0);
    assert_eq!(
        event
            .data
            .request_metadata
            .as_ref()
            .and_then(|value| value.get("billing_snapshot"))
            .and_then(|value| value.get("status"))
            .and_then(Value::as_str),
        Some("complete")
    );
}

#[tokio::test]
async fn usage_runtime_access_reads_base_request_record_level_as_basic() {
    let state = GatewayDataState::disabled()
        .with_system_config_values_for_tests([("request_record_level".to_string(), json!("base"))]);

    let level = UsageRuntimeAccess::request_record_level(&state)
        .await
        .expect("request record level should read");

    assert_eq!(level, UsageRequestRecordLevel::Basic);
}

#[tokio::test]
async fn usage_runtime_access_honors_explicit_full_http_capture() {
    let state = GatewayDataState::disabled()
        .with_system_config_values_for_tests([("request_record_level".to_string(), json!("full"))]);

    let level = UsageRuntimeAccess::request_record_level(&state)
        .await
        .expect("request record level should read");

    assert_eq!(level, UsageRequestRecordLevel::Full);
}

#[tokio::test]
async fn usage_runtime_access_honors_legacy_full_without_overriding_current_config() {
    let state = GatewayDataState::disabled()
        .with_system_config_values_for_tests([("request_log_level".to_string(), json!(" FULL "))]);
    assert_eq!(
        UsageRuntimeAccess::request_record_level(&state)
            .await
            .unwrap(),
        UsageRequestRecordLevel::Full
    );

    let state = state.with_system_config_values_for_tests([
        ("request_log_level".to_string(), json!("full")),
        ("request_record_level".to_string(), json!("basic")),
    ]);
    assert_eq!(
        UsageRuntimeAccess::request_record_level(&state)
            .await
            .unwrap(),
        UsageRequestRecordLevel::Basic
    );
}

#[tokio::test]
async fn usage_runtime_access_falls_back_to_legacy_request_log_level_alias() {
    let state = GatewayDataState::disabled()
        .with_system_config_values_for_tests([("request_log_level".to_string(), json!("headers"))]);

    let level = UsageRuntimeAccess::request_record_level(&state)
        .await
        .expect("legacy request log level should read");

    assert_eq!(level, UsageRequestRecordLevel::Basic);
}

#[tokio::test]
async fn usage_runtime_access_defaults_missing_request_record_level_to_basic() {
    let state = GatewayDataState::disabled();

    let level = UsageRuntimeAccess::request_record_level(&state)
        .await
        .expect("missing request record level should fall back");

    assert_eq!(level, UsageRequestRecordLevel::Basic);
}

#[tokio::test]
async fn usage_runtime_access_ignores_legacy_body_capture_limits() {
    let state = GatewayDataState::disabled().with_system_config_values_for_tests([
        ("max_request_body_size".to_string(), json!(1234)),
        ("max_response_body_size".to_string(), json!(5678)),
    ]);

    let policy = UsageRuntimeAccess::body_capture_policy(&state)
        .await
        .expect("body capture policy should read");

    assert_eq!(policy.record_level, UsageRequestRecordLevel::Basic);
    assert_eq!(policy.max_body_bytes, None);
}

#[tokio::test]
async fn usage_runtime_access_fails_closed_for_unknown_record_level() {
    let state = GatewayDataState::disabled().with_system_config_values_for_tests([(
        "request_record_level".to_string(),
        json!("everything"),
    )]);

    let level = UsageRuntimeAccess::request_record_level(&state)
        .await
        .expect("request record level should read");

    assert_eq!(level, UsageRequestRecordLevel::Basic);
}

#[tokio::test]
async fn usage_runtime_access_reads_body_capture_storage_controls() {
    let state = GatewayDataState::disabled().with_system_config_values_for_tests([
        (
            "request_record_compact_base64_images".to_string(),
            json!(true),
        ),
        ("request_record_max_body_size_kb".to_string(), json!(512)),
    ]);

    let policy = UsageRuntimeAccess::body_capture_policy(&state)
        .await
        .expect("body capture policy should read");

    assert!(policy.compact_base64_images);
    assert_eq!(policy.max_body_bytes, Some(512 * 1024));
}

#[tokio::test]
async fn usage_runtime_access_treats_zero_body_capture_limit_as_unlimited() {
    let state = GatewayDataState::disabled().with_system_config_values_for_tests([(
        "request_record_max_body_size_kb".to_string(),
        json!(0),
    )]);

    let policy = UsageRuntimeAccess::body_capture_policy(&state)
        .await
        .expect("body capture policy should read");

    assert_eq!(policy.max_body_bytes, None);
}
