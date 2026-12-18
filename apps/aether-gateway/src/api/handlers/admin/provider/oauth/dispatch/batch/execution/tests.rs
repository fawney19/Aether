use super::super::parse::parse_admin_provider_oauth_batch_import_entries;
use super::{
    can_fallback_batch_refresh_to_access_token, codex_agent_identity_auth_config_from_import,
    sanitize_windsurf_batch_import_error, validate_batch_access_token_import,
};
use aether_oauth::protocol::OAuthError;
use serde_json::json;

#[test]
fn windsurf_batch_import_error_redacts_http_body() {
    let error = OAuthError::HttpStatus {
        status_code: 401,
        body_excerpt: "sessionToken=devin-session-token$secret".to_string(),
    };

    let detail = sanitize_windsurf_batch_import_error(&error);

    assert_eq!(detail, "Windsurf 凭据验证失败: HTTP 401");
    assert!(!detail.contains("devin-session-token$secret"));
}

#[test]
fn windsurf_batch_import_error_redacts_provider_detail() {
    let error = OAuthError::invalid_response("apiKey=sk-secret token=secret-token");

    let detail = sanitize_windsurf_batch_import_error(&error);

    assert_eq!(detail, "Windsurf 凭据验证失败");
    assert!(!detail.contains("sk-secret"));
    assert!(!detail.contains("secret-token"));
}

#[test]
fn claude_batch_refresh_failure_never_falls_back_to_imported_access_token() {
    assert!(!can_fallback_batch_refresh_to_access_token(
        "claude_code",
        Some("sk-ant-oat01-stale")
    ));
    assert!(can_fallback_batch_refresh_to_access_token(
        "codex",
        Some("fallback-access-token")
    ));
}

#[test]
fn claude_batch_access_only_requires_oat_prefix_and_future_expiry() {
    let now = 2_000_000_000;
    assert!(validate_batch_access_token_import(
        "claude_code",
        "sk-ant-oat01-valid",
        Some(now + 3600),
        now,
    )
    .is_ok());
    assert!(
        validate_batch_access_token_import("claude_code", "not-an-oat", Some(now + 3600), now,)
            .is_err()
    );
    assert!(validate_batch_access_token_import(
        "claude_code",
        "sk-ant-oat01-missing-expiry",
        None,
        now,
    )
    .is_err());
    assert!(validate_batch_access_token_import(
        "claude_code",
        "sk-ant-oat01-expired",
        Some(now),
        now,
    )
    .is_err());
}

#[test]
fn normalizes_codex_agent_identity_import_without_access_token() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "codex",
        r#"{
                "type":"sub2api-data",
                "version":1,
                "accounts":[{
                    "name":"agent@example.com",
                    "platform":"openai",
                    "credentials":{
                        "auth_mode":"agentIdentity",
                        "id_token":"stale-id-token",
                        "sessionToken":"stale-session-token",
                        "apiKey":"stale-api-key",
                        "cookie":"stale-cookie",
                        "headers":{
                            "authorization":"Bearer stale-bearer-token",
                            "cookie":"stale-header-cookie",
                            "x-api-key":"stale-header-api-key"
                        },
                        "profile":{"token":"stale-deep-token"},
                        "agent_identity":{
                            "agent_runtime_id":"runtime-1",
                            "agent_private_key":"MC4CAQAwBQYDK2VwBCIEIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
                            "accountId":"account-1",
                            "chatgptUserId":"user-1",
                            "chatgptAccountIsFedramp":true,
                            "access_token":"stale-access-token",
                            "refreshToken":"stale-refresh-token",
                            "headers":{"authorization":"Bearer stale-nested-bearer"}
                        }
                    }
                }]
            }"#,
    );

    let auth_config = codex_agent_identity_auth_config_from_import(&entries[0])
        .expect("Agent Identity import should validate")
        .expect("Agent Identity config should be recognized");

    assert_eq!(auth_config.get("provider_type"), Some(&json!("codex")));
    assert_eq!(auth_config.get("auth_mode"), Some(&json!("agentIdentity")));
    assert_eq!(
        auth_config.get("agent_runtime_id"),
        Some(&json!("runtime-1"))
    );
    assert_eq!(auth_config.get("account_id"), Some(&json!("account-1")));
    assert_eq!(auth_config.get("user_id"), Some(&json!("user-1")));
    assert_eq!(auth_config.get("is_fedramp"), Some(&json!(true)));
    assert_eq!(
        auth_config.get("account_name"),
        Some(&json!("agent@example.com"))
    );
    assert!(!auth_config.contains_key("id_token"));
    assert!(auth_config
        .get("agent_identity")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|nested| !nested.contains_key("access_token")));
    let serialized = serde_json::to_string(&auth_config).expect("auth config should serialize");
    for secret in [
        "stale-id-token",
        "stale-session-token",
        "stale-api-key",
        "stale-cookie",
        "stale-bearer-token",
        "stale-header-cookie",
        "stale-header-api-key",
        "stale-deep-token",
        "stale-access-token",
        "stale-refresh-token",
        "stale-nested-bearer",
    ] {
        assert!(!serialized.contains(secret), "secret leaked: {secret}");
    }
    for forbidden_key in [
        "access_token",
        "refreshToken",
        "sessionToken",
        "apiKey",
        "cookie",
        "headers",
        "profile",
    ] {
        assert!(
            !serialized.contains(forbidden_key),
            "forbidden key persisted: {forbidden_key}"
        );
    }
}
