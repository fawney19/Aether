use super::*;
use serde_json::json;

fn sample_key(auth_type: &str) -> StoredProviderCatalogKey {
    StoredProviderCatalogKey::new(
        "key-1".to_string(),
        "provider-codex".to_string(),
        "Codex OAuth".to_string(),
        auth_type.to_string(),
        None,
        true,
    )
    .expect("sample key should build")
}

#[test]
fn oauth_status_filter_uses_auth_config_expiry_for_visible_expired_state() {
    let key = sample_key("oauth");
    let oauth_snapshot_value = json!({"code": "none", "label": null});
    let auth_config_value = json!({"expires_at": 1_000u64});

    assert_eq!(
        admin_pool_oauth_status_filter(
            &key,
            "codex",
            auth_config_value.as_object(),
            oauth_snapshot_value.as_object(),
            2_000,
        ),
        Some("expired")
    );
}

#[test]
fn oauth_status_filter_matches_deleted_agent_runtime_as_invalid() {
    let mut key = sample_key("oauth");
    key.oauth_invalid_at_unix_secs = Some(1_784_728_663);
    key.oauth_invalid_reason = Some("[REQUEST_FAILED] Agent runtime has been deleted.".to_string());
    let status_snapshot = provider_key_status_snapshot_payload(&key, "codex");

    assert_eq!(
        admin_pool_oauth_status_filter(
            &key,
            "codex",
            None,
            status_snapshot.get("oauth").and_then(Value::as_object),
            1_784_729_000,
        ),
        Some("invalid")
    );
}

#[test]
fn codex_cycle_usage_request_uses_actual_monthly_window_boundaries() {
    let key = sample_key("oauth");
    let reset_at = 5_000_000u64;
    let now = 3_000_000u64;
    let window = json!({
        "code": "monthly",
        "label": "月",
        "scope": "account",
        "reset_at": reset_at,
        "window_minutes": 43_800u64
    });

    let request = admin_pool_codex_cycle_usage_request(
        &key,
        window.as_object().expect("window should be object"),
        now,
    )
    .expect("monthly usage request should build");

    assert_eq!(request.window_code, "monthly");
    assert_eq!(request.start_unix_secs, reset_at - 43_800 * 60);
    assert_eq!(request.end_unix_secs, now);
}

#[test]
fn codex_cycle_usage_request_ignores_zero_and_spark_windows() {
    let key = sample_key("oauth");
    for window in [
        json!({
            "code": "weekly",
            "scope": "account",
            "reset_at": 5_000_000u64,
            "window_minutes": 0
        }),
        json!({
            "code": "spark_weekly",
            "scope": "account",
            "reset_at": 5_000_000u64,
            "window_minutes": 10_080
        }),
    ] {
        assert!(admin_pool_codex_cycle_usage_request(
            &key,
            window.as_object().expect("window should be object"),
            3_000_000,
        )
        .is_none());
    }
}

#[test]
fn oauth_status_filter_prefers_catalog_key_expiry_over_auth_config_expiry() {
    let mut key = sample_key("oauth");
    key.expires_at_unix_secs = Some(3_000);
    let oauth_snapshot_value = json!({"code": "none", "label": null});
    let auth_config_value = json!({"expires_at": 1_000u64});

    assert_eq!(
        admin_pool_oauth_status_filter(
            &key,
            "codex",
            auth_config_value.as_object(),
            oauth_snapshot_value.as_object(),
            2_000,
        ),
        None
    );
}

#[test]
fn oauth_status_filter_ignores_auth_config_expiry_for_non_oauth_keys() {
    let key = sample_key("api_key");
    let oauth_snapshot_value = json!({"code": "none", "label": null});
    let auth_config_value = json!({"expires_at": 1_000u64});

    assert_eq!(
        admin_pool_oauth_status_filter(
            &key,
            "codex",
            auth_config_value.as_object(),
            oauth_snapshot_value.as_object(),
            2_000,
        ),
        None
    );
}
