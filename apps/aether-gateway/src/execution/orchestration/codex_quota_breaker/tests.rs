use std::collections::BTreeMap;

use serde_json::json;

use super::{
    codex_quota_breaker_blocks_candidate, codex_quota_breaker_keys,
    codex_quota_breaker_keys_from_report_context, codex_quota_breaker_ttl,
    codex_quota_exhaustion_reset_at, install_codex_quota_exhaustion_breaker,
};
use crate::AppState;

#[test]
fn account_scope_is_shared_across_catalog_keys() {
    let first = codex_quota_breaker_keys(Some("key-first"), Some("account-123"));
    let second = codex_quota_breaker_keys(Some("key-second"), Some("account-123"));

    assert_eq!(first.first(), second.first());
    assert_ne!(first.last(), second.last());
    assert!(!first.first().is_some_and(|key| key.contains("account-123")));
}

#[test]
fn report_context_and_planned_headers_use_the_same_account_scope() {
    let report_context = json!({
        "key_id": "key-first",
        "provider_request_headers": {
            "ChatGPT-Account-ID": "account-123"
        }
    });
    let context_keys = codex_quota_breaker_keys_from_report_context(Some(&report_context));
    let planned_keys = codex_quota_breaker_keys(Some("key-second"), Some("account-123"));

    assert_eq!(context_keys.first(), planned_keys.first());
}

#[test]
fn ttl_uses_the_exhausted_window_reset_deadline() {
    let (ttl, reset_at) = codex_quota_breaker_ttl(
        &json!({
            "primary_used_percent": 100,
            "primary_reset_at": 1_000,
            "secondary_used_percent": 10,
            "secondary_reset_at": 2_000,
        }),
        500,
    );

    assert_eq!(ttl, 500);
    assert_eq!(reset_at, Some(1_000));
}

#[test]
fn ttl_falls_back_when_an_error_has_no_reset_metadata() {
    let (ttl, reset_at) = codex_quota_breaker_ttl(&json!({"allowed": false}), 500);

    assert_eq!(ttl, 300);
    assert_eq!(reset_at, None);
}

#[test]
fn reset_deadline_uses_relative_metadata_when_absolute_reset_is_stale() {
    assert_eq!(
        codex_quota_exhaustion_reset_at(
            &json!({
                "primary_used_percent": 100,
                "primary_reset_at": 999,
                "primary_reset_after_seconds": 120,
            }),
            1_000,
        ),
        Some(1_120)
    );
}

#[test]
fn account_header_matching_is_case_insensitive() {
    let headers = BTreeMap::from([("CHATGPT-ACCOUNT-ID".to_string(), "account-123".to_string())]);
    let keys = codex_quota_breaker_keys(
        Some("key-first"),
        headers.iter().find_map(|(name, value)| {
            name.eq_ignore_ascii_case("chatgpt-account-id")
                .then_some(value.as_str())
        }),
    );

    assert_eq!(keys.len(), 2);
}

#[tokio::test]
async fn exhausted_account_immediately_blocks_a_different_catalog_key() {
    let state = AppState::new().expect("gateway state should build");
    let report_context = json!({
        "key_id": "key-first",
        "provider_request_headers": {
            "ChatGPT-Account-ID": "account-123"
        }
    });
    let quota_metadata = json!({
        "allowed": false,
        "limit_reached": true,
        "primary_used_percent": 100,
        "primary_reset_after_seconds": 60,
    });

    assert!(install_codex_quota_exhaustion_breaker(
        &state,
        Some(&report_context),
        &quota_metadata,
        "test",
    )
    .await
    .expect("breaker installation should succeed"));

    let same_account_other_key =
        BTreeMap::from([("chatgpt-account-id".to_string(), "account-123".to_string())]);
    assert!(codex_quota_breaker_blocks_candidate(
        &state,
        Some("codex"),
        Some("key-second"),
        &same_account_other_key,
    )
    .await
    .expect("breaker lookup should succeed"));

    let other_account =
        BTreeMap::from([("chatgpt-account-id".to_string(), "account-456".to_string())]);
    assert!(!codex_quota_breaker_blocks_candidate(
        &state,
        Some("codex"),
        Some("key-second"),
        &other_account,
    )
    .await
    .expect("breaker lookup should succeed"));
}
