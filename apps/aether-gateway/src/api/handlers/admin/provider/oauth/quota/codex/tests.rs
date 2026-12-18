use super::*;

#[test]
fn codex_reset_credit_detail_count_overrides_usage_count() {
    let mut metadata = json!({
        "reset_credits": {
            "available_count": 0,
            "detail_source": "wham_usage"
        }
    })
    .as_object()
    .cloned()
    .expect("metadata object");
    let detail = json!({
        "reset_credits": {
            "available_count": 2,
            "detail_source": "wham_readonly"
        }
    });

    merge_codex_reset_credit_detail_metadata(&mut metadata, &detail);

    assert_eq!(
        metadata
            .get("reset_credits")
            .and_then(Value::as_object)
            .and_then(|credits| credits.get("available_count")),
        Some(&json!(2u64))
    );
}

#[test]
fn codex_reset_credit_only_allows_usage_drop_after_confirmed_redemption() {
    assert!(codex_reset_credit_outcome_allows_usage_drop("reset"));
    assert!(codex_reset_credit_outcome_allows_usage_drop(
        "already_redeemed"
    ));
    assert!(!codex_reset_credit_outcome_allows_usage_drop(
        "nothing_to_reset"
    ));
    assert!(!codex_reset_credit_outcome_allows_usage_drop("no_credit"));
    assert!(!codex_reset_credit_outcome_allows_usage_drop("unknown"));
}

#[test]
fn codex_reset_credit_detail_failure_records_attempt_time() {
    let mut metadata = Map::new();

    mark_codex_reset_credit_detail_failed(&mut metadata, 1_777_000_000, "request failed");

    assert_eq!(
        metadata
            .get("reset_credits")
            .and_then(Value::as_object)
            .and_then(|credits| credits.get("updated_at")),
        Some(&json!(1_777_000_000u64))
    );
}

#[test]
fn codex_reset_credit_detail_truncation_preserves_utf8_boundaries() {
    let detail = format!("{}密钥", "a".repeat(239));

    let truncated = truncate_codex_reset_credit_detail_error(detail);

    assert_eq!(truncated, format!("{}…", "a".repeat(239)));
}

#[test]
fn codex_quota_refresh_error_projection_discards_internal_details() {
    let secrets = [
        "https://user:password@internal.test/v1/quota?q=secret",
        "Authorization: Bearer upstream-secret",
        "user:password",
        "upstream-secret",
    ];
    let connection_error = GatewayError::Internal(format!(
        "connection failed for {}; {}",
        secrets[0], secrets[1]
    ));
    let generic_error = GatewayError::Internal(format!(
        "repository failure while processing {}; {}",
        secrets[0], secrets[1]
    ));
    let timeout_error = GatewayError::LocalExecutionPlanningTimeout {
        trace_id: secrets[1].to_string(),
        phase: "quota_refresh",
        timeout_ms: 5_000,
    };

    let projected = [
        safe_codex_quota_refresh_error(&connection_error),
        safe_codex_quota_refresh_error(&generic_error),
        safe_codex_quota_refresh_error(&timeout_error),
    ];

    assert_eq!(projected[0], "Quota refresh connection failed");
    assert_eq!(projected[1], "Quota refresh failed");
    assert_eq!(projected[2], "Quota refresh timed out");
    for safe_error in projected {
        for secret in secrets {
            assert!(!safe_error.contains(secret));
        }
    }
}

#[test]
fn codex_quota_coverage_only_replaces_observed_window_families() {
    assert_eq!(
        codex_quota_window_coverage(Some(&json!({"credits":{"balance":5}}))),
        aether_admin::provider::quota::CodexQuotaWindowCoverage::Patch
    );
    assert_eq!(
        codex_quota_window_coverage(None),
        aether_admin::provider::quota::CodexQuotaWindowCoverage::Patch
    );
    assert_eq!(
        codex_quota_window_coverage(Some(&json!({
            "rate_limit":{"primary_window":{}}
        }))),
        aether_admin::provider::quota::CodexQuotaWindowCoverage::AccountSnapshot
    );
    assert_eq!(
        codex_quota_window_coverage(Some(&json!({
            "rate_limit":{"primary_window":{}},
            "additional_rate_limits":[]
        }))),
        aether_admin::provider::quota::CodexQuotaWindowCoverage::FullSnapshot
    );
}
