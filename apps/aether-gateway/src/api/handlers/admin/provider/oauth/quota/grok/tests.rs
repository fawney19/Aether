use super::{
    build_grok_quota_cookie, build_grok_quota_headers, grok_pool_tier_hint_for_refresh,
    grok_quota_error_detail, grok_quota_invalid_reason, grok_quota_result_message,
    parse_grok_rate_limits,
};
use crate::api::handlers::admin::provider::shared::payloads::OAUTH_REFRESH_FAILED_PREFIX;
use aether_contracts::{ExecutionResult, ResponseBody};
use aether_data_contracts::repository::provider_catalog::StoredProviderCatalogKey;
use base64::Engine as _;
use serde_json::json;
use std::collections::BTreeMap;

fn sample_key(
    status_snapshot: Option<serde_json::Value>,
    upstream_metadata: Option<serde_json::Value>,
) -> StoredProviderCatalogKey {
    let mut key = StoredProviderCatalogKey::new(
        "key-1".to_string(),
        "provider-1".to_string(),
        "key-1".to_string(),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should build");
    key.status_snapshot = status_snapshot;
    key.upstream_metadata = upstream_metadata;
    key
}

#[test]
fn quota_cookie_preserves_grok_session_and_clearance() {
    let auth_config = json!({
        "sso_token": "sso=abc",
        "sso_rw_token": "sso-rw=rw",
        "cf_clearance": "cf"
    });

    let cookie = build_grok_quota_cookie(Some(&auth_config)).expect("cookie should build");

    assert_eq!(cookie, "sso=abc; sso-rw=rw; cf_clearance=cf");
}

#[test]
fn quota_cookie_removes_duplicate_session_cookies_from_cf_profile() {
    let auth_config = json!({
        "sso_token": "abc",
        "sso_rw_token": "rw",
        "cf_cookies": "i18nextLng=zh; sso=ignored; sso-rw=ignored-rw; cf_clearance=cf"
    });

    let cookie = build_grok_quota_cookie(Some(&auth_config)).expect("cookie should build");

    assert_eq!(cookie, "sso=abc; sso-rw=rw; i18nextLng=zh; cf_clearance=cf");
}

#[test]
fn quota_headers_use_resolved_transport_profile_user_agent() {
    let auth_config = json!({
        "sso_token": "abc",
        "user_agent": "Mozilla/5.0 custom"
    });
    let transport_profile = aether_provider_transport::grok_browser_resolved_transport_profile(
        Some("chrome137"),
        "test",
    )
    .expect("profile should resolve");

    let headers = build_grok_quota_headers(
        Some(&auth_config),
        Some(&transport_profile),
        "https://grok.com",
    )
    .expect("headers should build");

    assert!(headers
        .get("user-agent")
        .is_some_and(|value| value.contains("Chrome/137.0.0.0")));
    assert_eq!(
        headers.get("sec-ch-ua"),
        Some(&r#""Google Chrome";v="137", "Chromium";v="137", "Not(A:Brand";v="24""#.to_string())
    );
}

#[test]
fn quota_headers_default_to_chrome136_clearance_profile() {
    let auth_config = json!({
        "sso_token": "abc"
    });

    let transport_profile =
        aether_provider_transport::grok_browser_resolved_transport_profile(None, "test")
            .expect("profile should resolve");
    let headers = build_grok_quota_headers(
        Some(&auth_config),
        Some(&transport_profile),
        "https://grok.com",
    )
    .expect("headers should build");

    assert!(headers
        .get("user-agent")
        .is_some_and(|value| value.contains("Chrome/136.0.0.0")));
    assert_eq!(
        headers.get("sec-ch-ua"),
        Some(&r#""Google Chrome";v="136", "Chromium";v="136", "Not(A:Brand";v="24""#.to_string())
    );
    assert_eq!(
        headers.get("sec-ch-ua-platform"),
        Some(&r#""macOS""#.to_string())
    );
    assert!(headers.contains_key("x-statsig-id"));
    assert!(headers.contains_key("x-xai-request-id"));
}

#[test]
fn quota_headers_do_not_mark_rate_limits_as_grok_app_chat_runtime() {
    let auth_config = json!({
        "sso_token": "abc"
    });

    let transport_profile =
        aether_provider_transport::grok_browser_resolved_transport_profile(None, "test")
            .expect("profile should resolve");
    let headers = build_grok_quota_headers(
        Some(&auth_config),
        Some(&transport_profile),
        "https://grok.com",
    )
    .expect("headers should build");

    assert!(!headers.contains_key(aether_provider_transport::GROK_INTERNAL_HEADER));
}

#[test]
fn parses_grok_wait_time_seconds_as_authoritative_reset_delay() {
    let body = json!({
        "windowSizeSeconds": 86_400,
        "remainingQueries": 0,
        "waitTimeSeconds": 12_648,
        "totalQueries": 30,
        "lowEffortRateLimits": null,
        "highEffortRateLimits": null
    });

    let rate_limits = parse_grok_rate_limits(&body).expect("rate limits should parse");

    assert_eq!(rate_limits.remaining, 0.0);
    assert_eq!(rate_limits.total, 30.0);
    assert_eq!(rate_limits.window_seconds, 86_400);
    assert_eq!(rate_limits.wait_time_seconds, Some(12_648));
    assert_eq!(rate_limits.reset_after_seconds(), 12_648);
    assert_eq!(rate_limits.reset_at_source(), "grok_rate_limits_wait_time");
}

#[test]
fn parses_grok_rate_limits_falls_back_to_window_when_wait_time_is_absent() {
    let body = json!({
        "windowSizeSeconds": 86_400,
        "remainingQueries": 12,
        "totalQueries": 30
    });

    let rate_limits = parse_grok_rate_limits(&body).expect("rate limits should parse");

    assert_eq!(rate_limits.remaining, 12.0);
    assert_eq!(rate_limits.total, 30.0);
    assert_eq!(rate_limits.window_seconds, 86_400);
    assert_eq!(rate_limits.wait_time_seconds, None);
    assert_eq!(rate_limits.reset_after_seconds(), 86_400);
    assert_eq!(rate_limits.reset_at_source(), "grok_rate_limits_window");
}

#[test]
fn infers_grok_pool_tier_from_live_quota_totals() {
    let key = sample_key(
        Some(json!({
            "quota": {
                "pool_tier": "heavy"
            }
        })),
        None,
    );

    assert_eq!(
        grok_pool_tier_hint_for_refresh(&key, Some(&json!({}))),
        Some("heavy")
    );
}

#[test]
fn infers_basic_grok_pool_tier_from_fast_quota_when_auto_is_absent() {
    let key = sample_key(
        None,
        Some(json!({
            "grok": {
                "plan_type": "basic"
            }
        })),
    );

    assert_eq!(grok_pool_tier_hint_for_refresh(&key, None), Some("basic"));
}

#[test]
fn cloudflare_challenge_403_is_not_account_block() {
    let body = "<!DOCTYPE html><html><head><title>Just a moment...</title></head><body>Cloudflare</body></html>";
    let result = ExecutionResult {
        request_id: "grok-quota:test".to_string(),
        candidate_id: None,
        status_code: 403,
        headers: BTreeMap::new(),
        response_observation: None,
        body: Some(ResponseBody {
            json_body: None,
            body_bytes_b64: Some(base64::engine::general_purpose::STANDARD.encode(body)),
        }),
        telemetry: None,
        error: None,
    };

    let detail = grok_quota_error_detail(&result).expect("html body should be decoded");
    let reason = grok_quota_invalid_reason(result.status_code, Some(&detail));

    assert!(reason.starts_with("[REFRESH_FAILED] "));
    assert!(!reason.starts_with("[ACCOUNT_BLOCK] "));
    assert!(reason.contains("Cloudflare"));
}

#[test]
fn quota_error_detail_is_bounded_before_copying_json_message() {
    let message = format!("{}界", "x".repeat(crate::MAX_ERROR_BODY_BYTES));
    let result = ExecutionResult {
        request_id: "grok-quota:oversized-json".to_string(),
        candidate_id: None,
        status_code: 500,
        headers: BTreeMap::new(),
        response_observation: None,
        body: Some(ResponseBody {
            json_body: Some(json!({"error": {"message": message}})),
            body_bytes_b64: None,
        }),
        telemetry: None,
        error: None,
    };

    let detail = grok_quota_error_detail(&result).expect("JSON error detail");

    assert_eq!(detail.len(), crate::MAX_ERROR_BODY_BYTES);
    assert!(detail.bytes().all(|byte| byte == b'x'));
}

#[test]
fn quota_error_detail_rejects_oversized_base64_before_decode() {
    let encoded_limit = crate::execution::runtime::transport::maximum_base64_len_for_decoded_limit(
        crate::MAX_ERROR_BODY_BYTES,
    );
    let result = ExecutionResult {
        request_id: "grok-quota:oversized-base64".to_string(),
        candidate_id: None,
        status_code: 500,
        headers: BTreeMap::new(),
        response_observation: None,
        body: Some(ResponseBody {
            json_body: None,
            body_bytes_b64: Some("A".repeat(encoded_limit + 1)),
        }),
        telemetry: None,
        error: None,
    };

    assert_eq!(grok_quota_error_detail(&result), None);
}

#[test]
fn quota_result_message_removes_status_prefix() {
    let reason = format!("{OAUTH_REFRESH_FAILED_PREFIX}Grok Cloudflare 验证失败");

    assert_eq!(
        grok_quota_result_message(&reason),
        "Grok Cloudflare 验证失败"
    );
}

#[test]
fn quota_invalid_reason_does_not_persist_upstream_credentials() {
    let reason = grok_quota_invalid_reason(
        401,
        Some("authorization=Bearer upstream-secret https://user:pass@example.test?q=secret"),
    );

    assert_eq!(reason, "[OAUTH_EXPIRED] Grok Token 无效或已过期");
    assert!(!reason.contains("upstream-secret"));
    assert!(!reason.contains("user:pass"));
}
