use super::*;
use aether_data_contracts::repository::provider_catalog::{
    StoredProviderCatalogKey, StoredProviderCatalogProvider,
};
use aether_data_runtime::repository::provider_catalog::InMemoryProviderCatalogReadRepository;
use serde_json::json;
use std::sync::Arc;

use crate::data::GatewayDataState;

fn codex_headers(used_percent: f64, reset_at: u64) -> BTreeMap<String, String> {
    BTreeMap::from([
        ("x-codex-plan-type".to_string(), "free".to_string()),
        (
            "x-codex-primary-used-percent".to_string(),
            used_percent.to_string(),
        ),
        ("x-codex-primary-reset-at".to_string(), reset_at.to_string()),
        (
            "x-codex-primary-window-minutes".to_string(),
            "300".to_string(),
        ),
    ])
}

fn codex_test_state(key_id: &str) -> AppState {
    let provider = StoredProviderCatalogProvider::new(
        "codex-provider".to_string(),
        "Codex".to_string(),
        None,
        "codex".to_string(),
    )
    .expect("provider should build");
    let key = StoredProviderCatalogKey::new(
        key_id.to_string(),
        provider.id.clone(),
        "Codex Key".to_string(),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should build");
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider],
        vec![],
        vec![key],
    ));
    AppState::new()
        .expect("gateway state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_provider_catalog_repository_for_tests(repository),
        )
}

async fn stored_codex_metadata(state: &AppState, key_id: &str) -> Value {
    state
        .read_provider_catalog_keys_by_ids(&[key_id.to_string()])
        .await
        .expect("key should reload")
        .pop()
        .and_then(|key| key.upstream_metadata)
        .and_then(|metadata| metadata.get("codex").cloned())
        .expect("codex metadata should exist")
}

#[tokio::test]
async fn out_of_order_codex_quota_reports_keep_max_usage_and_allow_next_reset() {
    clear_local_report_effect_caches_for_tests();
    let key_id = "codex-out-of-order-quota-key";
    let state = codex_test_state(key_id);
    let report_context = json!({"key_id": key_id});
    let reset_at = 2_000_000_000u64;
    let higher = codex_headers(60.0, reset_at);
    let lower = codex_headers(50.0, reset_at);

    let (higher_result, lower_result) = tokio::join!(
        sync_codex_quota_from_response_headers(&state, Some(&report_context), &higher),
        sync_codex_quota_from_response_headers(&state, Some(&report_context), &lower),
    );
    higher_result.expect("higher quota report should complete");
    lower_result.expect("lower quota report should complete");

    let stored = stored_codex_metadata(&state, key_id).await;
    assert_eq!(stored["primary_used_percent"], json!(60.0));
    assert_eq!(stored["primary_reset_at"], json!(reset_at));

    let next_reset_at = reset_at + 18_000;
    assert!(sync_codex_quota_from_response_headers(
        &state,
        Some(&report_context),
        &codex_headers(2.0, next_reset_at),
    )
    .await
    .expect("new reset quota report should complete"));
    let reset = stored_codex_metadata(&state, key_id).await;
    assert_eq!(reset["primary_used_percent"], json!(2.0));
    assert_eq!(reset["primary_reset_at"], json!(next_reset_at));
}

#[tokio::test]
async fn non_success_sync_report_does_not_persist_codex_quota_headers() {
    let key_id = "codex-non-success-sync-report";
    let state = codex_test_state(key_id);
    let payload = GatewaySyncReportRequest {
        trace_id: "trace-non-success-sync".to_string(),
        report_kind: "openai_responses_sync_error".to_string(),
        report_context: Some(json!({"key_id": key_id})),
        status_code: 401,
        headers: codex_headers(85.0, 2_000_000_000),
        body_json: None,
        client_body_json: None,
        body_base64: None,
        telemetry: None,
    };

    apply_local_report_effect(&state, LocalReportEffect::Sync { payload: &payload }).await;

    let stored = state
        .read_provider_catalog_keys_by_ids(&[key_id.to_string()])
        .await
        .expect("key should reload")
        .pop()
        .expect("key should exist");
    assert!(stored.upstream_metadata.is_none());
}

#[tokio::test]
async fn non_success_stream_report_does_not_persist_codex_quota_headers() {
    let key_id = "codex-non-success-stream-report";
    let state = codex_test_state(key_id);
    let payload = GatewayStreamReportRequest {
        trace_id: "trace-non-success-stream".to_string(),
        report_kind: "openai_responses_stream_error".to_string(),
        report_context: Some(json!({"key_id": key_id})),
        status_code: 429,
        headers: codex_headers(95.0, 2_000_000_000),
        provider_body_base64: None,
        provider_body_state: None,
        client_body_base64: None,
        client_body_state: None,
        terminal_summary: None,
        telemetry: None,
    };

    apply_local_report_effect(&state, LocalReportEffect::Stream { payload: &payload }).await;

    let stored = state
        .read_provider_catalog_keys_by_ids(&[key_id.to_string()])
        .await
        .expect("key should reload")
        .pop()
        .expect("key should exist");
    assert!(stored.upstream_metadata.is_none());
}

#[tokio::test]
async fn gemini_report_metadata_write_preserves_adaptive_and_other_provider_state() {
    let provider = StoredProviderCatalogProvider::new(
        "gemini-provider".to_string(),
        "Gemini CLI".to_string(),
        None,
        "gemini_cli".to_string(),
    )
    .expect("provider should build");
    let mut key = StoredProviderCatalogKey::new(
        "gemini-key".to_string(),
        "gemini-provider".to_string(),
        "Gemini Key".to_string(),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should build");
    key.learned_rpm_limit = Some(12);
    key.rpm_429_count = Some(3);
    key.upstream_metadata = Some(json!({
        "gemini_cli": {"credits":{"remaining":9}},
        "codex": {"remaining":7}
    }));
    key.status_snapshot = Some(json!({
        "quota": {"source":"old"},
        "observation_count": 4,
        "learning_confidence": 0.7,
        "oauth": {"invalid":false}
    }));
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider],
        vec![],
        vec![key],
    ));
    let state = AppState::new()
        .expect("gateway state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_provider_catalog_repository_for_tests(repository),
        );

    assert!(sync_gemini_cli_credits_from_report(
        &state,
        Some(&json!({"key_id":"gemini-key"})),
        Some(json!({"remaining":3,"total":10}))
    )
    .await
    .expect("report metadata should update"));

    let stored = state
        .read_provider_catalog_keys_by_ids(&["gemini-key".to_string()])
        .await
        .expect("key should reload")
        .pop()
        .expect("key should exist");
    assert_eq!(stored.learned_rpm_limit, Some(12));
    assert_eq!(stored.rpm_429_count, Some(3));
    assert_eq!(
        stored.upstream_metadata.as_ref().unwrap()["codex"],
        json!({"remaining":7})
    );
    assert_eq!(
        stored.upstream_metadata.as_ref().unwrap()["gemini_cli"]["credits"]["remaining"],
        json!(3)
    );
    let status = stored.status_snapshot.expect("status should exist");
    assert_eq!(status["observation_count"], json!(4));
    assert_eq!(status["learning_confidence"], json!(0.7));
    assert_eq!(status["oauth"], json!({"invalid":false}));
    assert_eq!(status["quota"]["provider_type"], json!("gemini_cli"));
}

#[test]
fn grok_quota_feedback_decrements_the_matching_window() {
    let mut bucket = json!({
        "quota_by_model": {
            "quota_fast": {
                "display_name": "fast",
                "remaining": 30.0,
                "total": 30.0,
                "remaining_fraction": 1.0,
                "used_percent": 0.0,
                "is_exhausted": false
            }
        }
    })
    .as_object()
    .cloned()
    .expect("bucket should be object");

    assert!(grok_apply_quota_feedback(
        &mut bucket,
        "grok-4.20-fast",
        200,
        None,
        1_700_000_000
    ));

    let fast = bucket
        .get("quota_by_model")
        .and_then(Value::as_object)
        .and_then(|models| models.get("quota_fast"))
        .and_then(Value::as_object)
        .expect("fast window should exist");
    assert_eq!(fast.get("remaining"), Some(&json!(29.0)));
    assert_eq!(fast.get("remaining_fraction"), Some(&json!(29.0 / 30.0)));
    assert_eq!(fast.get("used_percent"), Some(&json!(100.0 / 30.0)));
    assert_eq!(fast.get("is_exhausted"), Some(&json!(false)));
}

#[test]
fn grok_report_context_model_requires_mapped_model() {
    assert_eq!(
        grok_report_context_model(Some(&json!({
            "model": "grok-4.20-0309-reasoning"
        }))),
        None
    );
    assert_eq!(
        grok_report_context_model(Some(&json!({
            "mapped_model": "grok-4.20-fast"
        }))),
        Some("grok-4.20-fast".to_string())
    );
}

#[test]
fn grok_quota_feedback_zeros_rate_limited_window() {
    let mut bucket = json!({
        "quota_by_model": {
            "quota_fast": {
                "display_name": "fast",
                "remaining": 1.0,
                "total": 30.0,
                "remaining_fraction": 1.0 / 30.0,
                "used_percent": 29.0 / 30.0 * 100.0,
                "is_exhausted": false
            }
        }
    })
    .as_object()
    .cloned()
    .expect("bucket should be object");

    assert!(grok_apply_quota_feedback(
        &mut bucket,
        "grok-4.20-fast",
        429,
        None,
        1_700_000_000
    ));

    let fast = bucket
        .get("quota_by_model")
        .and_then(Value::as_object)
        .and_then(|models| models.get("quota_fast"))
        .and_then(Value::as_object)
        .expect("fast window should exist");
    assert_eq!(fast.get("remaining"), Some(&json!(0.0)));
    assert_eq!(fast.get("remaining_fraction"), Some(&json!(0.0)));
    assert_eq!(fast.get("used_percent"), Some(&json!(100.0)));
    assert_eq!(fast.get("is_exhausted"), Some(&json!(true)));
}

#[test]
fn grok_quota_feedback_records_reset_after_when_upstream_mentions_wait_time() {
    let mut bucket = json!({
        "quota_by_model": {
            "quota_fast": {
                "display_name": "fast",
                "remaining": 1.0,
                "total": 30.0,
                "remaining_fraction": 1.0 / 30.0,
                "used_percent": 29.0 / 30.0 * 100.0,
                "is_exhausted": false,
                "reset_at": 10,
                "next_reset_at": 10
            }
        }
    })
    .as_object()
    .cloned()
    .expect("bucket should be object");

    let parsed = grok_quota_reset_after_seconds(
        Some(&json!({
            "error": {
                "message": "升级到 SuperGrok 获得更高使用上限，或等待 6小时 13分钟。"
            }
        })),
        None,
    );

    assert_eq!(parsed, Some(22_380));
    assert!(grok_apply_quota_feedback(
        &mut bucket,
        "grok-4.20-fast",
        503,
        parsed,
        1_700_000_000
    ));

    let fast = bucket
        .get("quota_by_model")
        .and_then(Value::as_object)
        .and_then(|models| models.get("quota_fast"))
        .and_then(Value::as_object)
        .expect("fast window should exist");
    assert_eq!(fast.get("remaining"), Some(&json!(0.0)));
    assert_eq!(fast.get("is_exhausted"), Some(&json!(true)));
    assert_eq!(fast.get("reset_after_seconds"), Some(&json!(22_380u64)));
    assert_eq!(fast.get("reset_at"), Some(&json!(1_700_022_380u64)));
    assert_eq!(fast.get("next_reset_at"), Some(&json!(1_700_022_380u64)));
    assert_eq!(
        fast.get("reset_at_source"),
        Some(&json!("grok_upstream_error"))
    );
}

#[test]
fn grok_realtime_quota_bucket_updates_observed_timestamp() {
    let mut bucket = json!({
        "updated_at": 1_600_000_000u64,
        "quota_by_model": {
            "quota_fast": {
                "display_name": "fast",
                "remaining": 1.0,
                "total": 30.0,
                "remaining_fraction": 1.0 / 30.0,
                "used_percent": 29.0 / 30.0 * 100.0,
                "is_exhausted": false
            }
        }
    })
    .as_object()
    .cloned()
    .expect("bucket should be object");

    grok_mark_quota_bucket_updated(&mut bucket, 1_700_000_000);

    assert_eq!(bucket.get("updated_at"), Some(&json!(1_700_000_000u64)));
}

#[test]
fn grok_wait_duration_parser_handles_english_and_chinese_messages() {
    assert_eq!(
        grok_wait_duration_seconds_from_text("wait 6h 13m"),
        Some(22_380)
    );
    assert_eq!(
        grok_wait_duration_seconds_from_text("等待 6小时13分钟"),
        Some(22_380)
    );
    assert_eq!(
        grok_wait_duration_seconds_from_text("no duration here"),
        None
    );
}
