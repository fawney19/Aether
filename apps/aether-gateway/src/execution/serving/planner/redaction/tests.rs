use serde_json::json;

use super::{sanitize_upstream_url_for_log, ChatPiiRedactionFeatureSettings};

#[test]
fn upstream_url_log_projection_removes_all_credential_carriers() {
    assert_eq!(
            sanitize_upstream_url_for_log(
                "https://user:password@api.example.test/v1/responses?api-version=2026-08-01&token=secret#fragment"
            ),
            "https://api.example.test/v1/responses"
        );
    assert_eq!(
        sanitize_upstream_url_for_log("/v1/responses?key=secret#fragment"),
        "/v1/responses"
    );
    for invalid in [
        "https://user:secret@invalid host/v1/responses",
        "//user:secret@api.example.test/v1/responses?token=hidden",
        "not-a-url?token=hidden",
        "data:text/plain,secret",
    ] {
        assert_eq!(
            sanitize_upstream_url_for_log(invalid),
            "<invalid-upstream-url>"
        );
    }
}

#[test]
fn chat_pii_redaction_feature_settings_only_control_enablement() {
    let mut settings = ChatPiiRedactionFeatureSettings::default();
    settings.merge_from_value(Some(&json!({
        "chat_pii_redaction": {
            "enabled": true
        }
    })));

    assert!(settings.effective_enabled());
}
