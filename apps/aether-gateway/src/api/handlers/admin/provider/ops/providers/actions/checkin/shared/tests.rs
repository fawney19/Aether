use super::admin_provider_ops_checkin_payload;
use serde_json::json;

#[test]
fn checkin_payload_keeps_metrics_without_copying_upstream_secrets() {
    let payload = admin_provider_ops_checkin_payload(
        &json!({
            "success": true,
            "message": "authorization=Bearer upstream-secret",
            "data": {
                "reward": 1.5,
                "streak_days": 3,
                "next_reward": 2.0,
                "api_key": "secret-api-key",
                "profile": {"access_token": "secret-token"}
            }
        }),
        Some("签到成功".to_string()),
    );

    assert_eq!(payload["reward"], json!(1.5));
    assert_eq!(payload["streak_days"], json!(3));
    assert_eq!(payload["next_reward"], json!(2.0));
    assert_eq!(payload["message"], json!("签到成功"));
    assert_eq!(payload["extra"], json!({}));
    let serialized = payload.to_string();
    assert!(!serialized.contains("upstream-secret"));
    assert!(!serialized.contains("secret-api-key"));
    assert!(!serialized.contains("secret-token"));
}
