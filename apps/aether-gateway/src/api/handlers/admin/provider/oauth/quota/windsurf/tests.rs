use serde_json::json;

#[test]
fn windsurf_probe_metadata_merges_user_status_models_and_rate_limit() {
    let metadata = super::merge_windsurf_probe_metadata(
        json!({
            "plan_name": "Pro",
            "daily_remaining_percent": 42.0,
            "updated_at": 1_770_000_000u64,
        }),
        Some(json!({
            "allowed_models_count": 2u64,
            "models": [
                {"model_uid": "claude-sonnet-4-5"},
                {"model_uid": "gpt-5-mini"}
            ],
            "updated_at": 1_770_000_010u64,
        })),
        Some(json!({
            "rate_limit": {
                "limited": true,
                "messages_remaining": 0.0,
                "retry_after_ms": 60_000u64
            },
            "updated_at": 1_770_000_020u64,
        })),
    );

    assert_eq!(metadata["plan_name"], json!("Pro"));
    assert_eq!(metadata["daily_remaining_percent"], json!(42.0));
    assert_eq!(metadata["allowed_models_count"], json!(2u64));
    assert_eq!(metadata["rate_limit"]["limited"], json!(true));
    assert_eq!(metadata["updated_at"], json!(1_770_000_020u64));
}

#[test]
fn windsurf_probe_detail_redacts_sensitive_values() {
    let detail = super::sanitize_windsurf_probe_detail(
        r#"{"error":{"message":"bad"},"apiKey":"sk-secret","sessionToken":"devin-session-token$secret"}"#,
    );

    assert_eq!(detail, "[REDACTED upstream error body]");
    assert!(!detail.contains("sk-secret"));
    assert!(!detail.contains("devin-session-token$secret"));
}

#[test]
fn windsurf_metadata_update_preserves_existing_bucket_fields() {
    let update = super::build_windsurf_metadata_update(
        Some(&json!({
            "windsurf": {
                "daily_remaining_percent": 0.0,
                "allowed_models_count": 3,
                "updated_at": 1u64
            }
        })),
        json!({
            "last_error": "HTTP 429",
            "rate_limit": {"limited": true},
            "updated_at": 2u64
        }),
    );

    assert_eq!(
        update.pointer("/windsurf/daily_remaining_percent"),
        Some(&json!(0.0))
    );
    assert_eq!(
        update.pointer("/windsurf/allowed_models_count"),
        Some(&json!(3))
    );
    assert_eq!(update.pointer("/windsurf/updated_at"), Some(&json!(2u64)));
    assert_eq!(
        update.pointer("/windsurf/rate_limit/limited"),
        Some(&json!(true))
    );
}
