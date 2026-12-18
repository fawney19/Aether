use super::*;
use serde_json::json;

#[test]
fn expired_codex_window_usage_is_zeroed_for_display() {
    let mut snapshot = json!({
        "quota": {
            "windows": [
                {
                    "code": "monthly",
                    "scope": "account",
                    "window_minutes": 43_800,
                    "reset_at": 1,
                    "usage": {
                        "request_count": 7,
                        "total_tokens": 700,
                        "total_cost_usd": "7.00000000"
                    }
                }
            ]
        }
    });

    admin_pool_prune_expired_codex_window_usage(&mut snapshot);

    let usage = &snapshot["quota"]["windows"][0]["usage"];
    assert_eq!(usage["request_count"], json!(0));
    assert_eq!(usage["total_tokens"], json!(0));
    assert_eq!(usage["total_cost_usd"], json!("0.00000000"));
}

#[test]
fn active_codex_window_usage_is_preserved_for_display() {
    let mut snapshot = json!({
        "quota": {
            "windows": [
                {
                    "code": "weekly",
                    "reset_at": 4_102_444_800u64,
                    "usage": {
                        "request_count": 3,
                        "total_tokens": 375,
                        "total_cost_usd": "0.60000000"
                    }
                }
            ]
        }
    });

    admin_pool_prune_expired_codex_window_usage(&mut snapshot);

    let usage = &snapshot["quota"]["windows"][0]["usage"];
    assert_eq!(usage["request_count"], json!(3));
    assert_eq!(usage["total_tokens"], json!(375));
    assert_eq!(usage["total_cost_usd"], json!("0.60000000"));
}

#[test]
fn codex_monthly_quota_is_rendered_from_actual_snapshot_window() {
    let quota_snapshot = json!({
        "provider_type": "codex",
        "code": "ok",
        "exhausted": false,
        "windows": [
            {
                "code": "monthly",
                "label": "月",
                "scope": "account",
                "used_ratio": 0.14,
                "remaining_ratio": 0.86,
                "window_minutes": 43_800
            }
        ]
    });
    let quota_snapshot = quota_snapshot.as_object().unwrap();

    assert_eq!(
        admin_pool_build_account_quota("codex", Some(quota_snapshot)),
        Some("月剩余 86.0%".to_string())
    );
}

#[test]
fn grok_model_quota_is_rendered_for_pool_rows() {
    let quota_snapshot = json!({
        "provider_type": "grok",
        "code": "ok",
        "exhausted": false,
        "plan_type": "heavy",
        "pool_tier": "heavy",
        "windows": [
            {
                "code": "model:quota_auto",
                "label": "auto",
                "scope": "model",
                "remaining_ratio": 0.4,
                "used_value": 90,
                "limit_value": 150
            },
            {
                "code": "model:quota_heavy",
                "label": "heavy",
                "scope": "model",
                "remaining_ratio": 0.0,
                "used_value": 20,
                "limit_value": 20
            }
        ]
    });
    let quota_snapshot = quota_snapshot.as_object().unwrap();

    assert_eq!(
        admin_pool_build_account_quota("grok", Some(quota_snapshot)),
        Some("Auto剩余 40.0% (60/150) | Heavy剩余 0.0% (0/20)".to_string())
    );
}

#[test]
fn xai_account_quota_is_rendered_as_remaining_percent() {
    let quota_snapshot = json!({
        "provider_type": "xai",
        "code": "ok",
        "exhausted": false,
        "plan_type": "SuperGrok",
        "windows": [
            {
                "code": "usage",
                "label": "周额度",
                "scope": "account",
                "used_ratio": 0.46,
                "remaining_ratio": 0.54
            }
        ]
    });
    let quota_snapshot = quota_snapshot.as_object().unwrap();

    assert_eq!(
        admin_pool_build_account_quota("xai", Some(quota_snapshot)),
        Some("剩余 54.0%".to_string())
    );
}
