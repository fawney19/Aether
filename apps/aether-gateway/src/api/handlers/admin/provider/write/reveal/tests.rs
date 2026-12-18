use super::provider_oauth_export_payload;
use serde_json::json;

#[test]
fn oauth_export_preserves_imported_request_headers() {
    let auth_config = json!({
        "provider_type": "codex",
        "email": "user@example.com",
        "headers": {
            "authorization": "Bearer imported-session",
            "chatgpt-account-id": "acct-1"
        }
    })
    .as_object()
    .cloned()
    .expect("auth_config should be an object");

    let payload = provider_oauth_export_payload("codex", &auth_config, None, Some("fallback"));

    assert_eq!(
        payload.get("headers"),
        Some(&json!({
            "authorization": "Bearer imported-session",
            "chatgpt-account-id": "acct-1"
        }))
    );
    assert_eq!(payload.get("access_token"), Some(&json!("fallback")));
}

#[test]
fn oauth_export_does_not_promote_imported_header_bearer_to_access_token() {
    let auth_config = json!({
        "provider_type": "codex",
        "email": "user@example.com",
        "headers": {
            "authorization": "Bearer imported-session"
        }
    })
    .as_object()
    .cloned()
    .expect("auth_config should be an object");

    let payload =
        provider_oauth_export_payload("codex", &auth_config, None, Some("imported-session"));

    assert_eq!(
        payload.get("headers"),
        Some(&json!({"authorization": "Bearer imported-session"}))
    );
    assert!(payload.get("access_token").is_none());
}

#[test]
fn oauth_export_keeps_explicit_access_token_even_with_header_bearer() {
    let auth_config = json!({
        "provider_type": "codex",
        "access_token": "jwt-access-token",
        "headers": {
            "authorization": "Bearer imported-session"
        }
    })
    .as_object()
    .cloned()
    .expect("auth_config should be an object");

    let payload =
        provider_oauth_export_payload("codex", &auth_config, None, Some("imported-session"));

    assert_eq!(
        payload.get("access_token"),
        Some(&json!("jwt-access-token"))
    );
    assert_eq!(
        payload.get("headers"),
        Some(&json!({"authorization": "Bearer imported-session"}))
    );
}
