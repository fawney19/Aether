use super::{normalize_feature_settings, normalize_user_self_feature_settings_update};
use serde_json::json;

#[test]
fn normalize_feature_settings_accepts_notification_push_service_permission() {
    let normalized = normalize_feature_settings(Some(json!({
        "notification_push_service": {"enabled": true}
    })))
    .expect("feature settings should normalize")
    .expect("feature settings should remain set");

    assert_eq!(
        normalized["notification_push_service"]["enabled"],
        json!(true)
    );
}

#[test]
fn user_self_feature_update_preserves_notification_push_permission() {
    let normalized = normalize_user_self_feature_settings_update(
        Some(json!({
            "chat_pii_redaction": {"enabled": true},
            "notification_push_service": {"enabled": false}
        })),
        Some(json!({
            "notification_push_service": {"enabled": true}
        })),
    )
    .expect("feature settings should normalize")
    .expect("feature settings should remain set");

    assert_eq!(
        normalized["notification_push_service"]["enabled"],
        json!(true)
    );
    assert_eq!(normalized["chat_pii_redaction"]["enabled"], json!(true));
}
