use super::{
    apply_single_import_hints, codex_access_token_identity_hints,
    codex_agent_identity_access_token_input, import_payload_requests_agent_identity,
    import_payload_requests_legacy_agent_identity, import_payload_string_any,
    import_payload_u64_any, sanitize_windsurf_import_error,
};
use crate::api::handlers::admin::provider::oauth::duplicates::codex_agent_identity_account_lock_keys;
use aether_oauth::protocol::OAuthError;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde_json::json;

fn unsigned_jwt(payload: serde_json::Value) -> String {
    let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"none","typ":"JWT"}"#);
    let payload = URL_SAFE_NO_PAD.encode(payload.to_string());
    format!("{header}.{payload}.signature")
}

#[test]
fn single_import_accepts_session_token_alias() {
    let payload = json!({
        "session_token": "session-1",
    })
    .as_object()
    .cloned()
    .expect("payload should be an object");

    assert_eq!(
        import_payload_string_any(&payload, &["access_token", "session_token"]).as_deref(),
        Some("session-1")
    );
}

#[test]
fn agent_identity_reads_access_token_and_ignores_session_token_alias() {
    let payload = json!({
        "accessToken": "access-token",
        "sessionToken": "session-token-must-not-win",
    })
    .as_object()
    .cloned()
    .expect("payload should be an object");

    assert_eq!(
        codex_agent_identity_access_token_input(&payload).as_deref(),
        Some("access-token")
    );
}

#[test]
fn new_agent_identity_flag_does_not_treat_session_token_as_access_token() {
    let payload = json!({
        "sessionToken": "session-token-must-not-be-used",
    })
    .as_object()
    .cloned()
    .expect("payload should be an object");

    assert_eq!(codex_agent_identity_access_token_input(&payload), None);
}

#[test]
fn access_token_agent_identity_hints_require_and_extract_chatgpt_identity() {
    let access_token = unsigned_jwt(json!({
        "https://api.openai.com/auth": {
            "chatgpt_account_id": "account-1",
            "chatgpt_user_id": "user-1",
            "chatgpt_plan_type": "plus",
            "chatgpt_account_is_fedramp": true
        },
        "https://api.openai.com/profile": {
            "email": "agent@example.com"
        }
    }));

    let hints = codex_access_token_identity_hints(&access_token)
        .expect("access token identity hints should parse");

    assert_eq!(hints.get("account_id"), Some(&json!("account-1")));
    assert_eq!(hints.get("user_id"), Some(&json!("user-1")));
    assert_eq!(hints.get("plan_type"), Some(&json!("plus")));
    assert_eq!(hints.get("is_fedramp"), Some(&json!(true)));
    assert_eq!(hints.get("email"), Some(&json!("agent@example.com")));
    assert!(!hints.contains_key("access_token"));
    assert!(!hints.contains_key("id_token"));
}

#[test]
fn access_token_agent_identity_hints_reject_missing_identity() {
    let access_token = unsigned_jwt(json!({
        "https://api.openai.com/auth": {
            "chatgpt_account_id": "account-1"
        }
    }));

    assert_eq!(
        codex_access_token_identity_hints(&access_token),
        Err("ChatGPT Access Token 缺少账号身份字段")
    );
}

#[test]
fn agent_identity_enrollment_lock_is_stable_and_account_scoped() {
    let first = json!({
        "account_id": "account-1",
        "user_id": "user-1",
    })
    .as_object()
    .cloned()
    .expect("identity hints should be an object");
    let second = json!({
        "account_id": "account-2",
        "user_id": "user-1",
    })
    .as_object()
    .cloned()
    .expect("identity hints should be an object");

    let first_keys = codex_agent_identity_account_lock_keys("provider-1", &first);
    assert_eq!(
        first_keys,
        codex_agent_identity_account_lock_keys("provider-1", &first)
    );
    assert_ne!(
        first_keys,
        codex_agent_identity_account_lock_keys("provider-1", &second)
    );
    assert_ne!(
        first_keys,
        codex_agent_identity_account_lock_keys("provider-2", &first)
    );
    assert!(first_keys
        .iter()
        .all(|key| !key.contains("account-1") && !key.contains("user-1")));
}

#[test]
fn agent_identity_flag_is_explicit_boolean_and_rejects_legacy_alias() {
    let payload = json!({
        "create_agent_identity": true,
    })
    .as_object()
    .cloned()
    .expect("payload should be an object");
    assert!(import_payload_requests_agent_identity(&payload));

    let string_payload = json!({
        "create_agent_identity": "true",
    })
    .as_object()
    .cloned()
    .expect("payload should be an object");
    assert!(!import_payload_requests_agent_identity(&string_payload));

    let legacy_payload = json!({
        "create_agent_identity_from_session_token": true,
    })
    .as_object()
    .cloned()
    .expect("payload should be an object");
    assert!(!import_payload_requests_agent_identity(&legacy_payload));
    assert!(import_payload_requests_legacy_agent_identity(
        &legacy_payload
    ));
}

#[test]
fn single_import_accepts_iso_expired_alias() {
    let payload = json!({
        "expired": "2030-01-01T00:00:00Z",
    })
    .as_object()
    .cloned()
    .expect("payload should be an object");

    assert_eq!(
        import_payload_u64_any(&payload, &["expires_at", "expiresAt", "expired"]),
        Some(1_893_456_000)
    );
}

#[test]
fn single_import_applies_antigravity_identity_hints() {
    let payload = json!({
        "cloudaicompanionProject": {
            "id": "project-antigravity-1"
        },
        "clientVersion": "1.99.0",
        "sessionId": "session-antigravity-1",
        "userAgent": "antigravity",
        "email": "anti@example.com"
    })
    .as_object()
    .cloned()
    .expect("payload should be an object");
    let mut auth_config = serde_json::Map::new();

    apply_single_import_hints("antigravity", &payload, &mut auth_config);

    assert_eq!(auth_config.get("email"), Some(&json!("anti@example.com")));
    assert_eq!(
        auth_config.get("project_id"),
        Some(&json!("project-antigravity-1"))
    );
    assert_eq!(auth_config.get("client_version"), Some(&json!("1.99.0")));
    assert_eq!(
        auth_config.get("session_id"),
        Some(&json!("session-antigravity-1"))
    );
    assert_eq!(auth_config.get("user_agent"), Some(&json!("antigravity")));
}

#[test]
fn single_import_preserves_distinct_top_level_access_token_for_export() {
    let payload = json!({
        "access_token": "jwt-access-token",
        "headers": {
            "authorization": "Bearer imported-session-token"
        },
    })
    .as_object()
    .cloned()
    .expect("payload should be an object");
    let mut auth_config = serde_json::Map::new();

    apply_single_import_hints("codex", &payload, &mut auth_config);

    assert_eq!(
        auth_config.get("access_token"),
        Some(&json!("jwt-access-token"))
    );
    assert_eq!(
        auth_config.get("headers"),
        Some(&json!({"authorization":"Bearer imported-session-token"}))
    );
}

#[test]
fn single_import_does_not_preserve_header_bearer_as_export_access_token() {
    let payload = json!({
        "access_token": "imported-session-token",
        "headers": {
            "authorization": "Bearer imported-session-token"
        },
    })
    .as_object()
    .cloned()
    .expect("payload should be an object");
    let mut auth_config = serde_json::Map::new();

    apply_single_import_hints("codex", &payload, &mut auth_config);

    assert!(auth_config.get("access_token").is_none());
    assert_eq!(
        auth_config.get("headers"),
        Some(&json!({"authorization":"Bearer imported-session-token"}))
    );
}

#[test]
fn single_import_does_not_preserve_access_token_from_refresh_token_payload_for_export() {
    let payload = json!({
        "refresh_token": "refresh-token",
        "access_token": "refreshed-access-token",
    })
    .as_object()
    .cloned()
    .expect("payload should be an object");
    let mut auth_config = serde_json::Map::new();

    apply_single_import_hints("codex", &payload, &mut auth_config);

    assert!(auth_config.get("access_token").is_none());
}

#[test]
fn windsurf_import_error_redacts_http_body() {
    let error = OAuthError::HttpStatus {
        status_code: 400,
        body_excerpt: "token=secret-token password=secret-password".to_string(),
    };

    let detail = sanitize_windsurf_import_error(&error);

    assert_eq!(detail, "Windsurf 凭据验证失败: HTTP 400");
    assert!(!detail.contains("secret-token"));
    assert!(!detail.contains("secret-password"));
}

#[test]
fn windsurf_import_error_redacts_invalid_response_detail() {
    let error =
        OAuthError::invalid_response("RegisterUser failed with firebase_id_token=secret-token");

    let detail = sanitize_windsurf_import_error(&error);

    assert_eq!(detail, "Windsurf 凭据验证失败");
    assert!(!detail.contains("secret-token"));
    assert!(!detail.contains("firebase_id_token"));
}

#[test]
fn windsurf_import_error_keeps_safe_post_auth_stage() {
    let error = OAuthError::invalid_response("WindsurfPostAuth response missing sessionToken");

    let detail = sanitize_windsurf_import_error(&error);

    assert_eq!(
        detail,
        "Windsurf 凭据验证失败: PostAuth 未返回 sessionToken"
    );
}
