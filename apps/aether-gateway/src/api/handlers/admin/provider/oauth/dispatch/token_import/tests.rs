use super::{
    build_provider_access_token_import_auth_config, decode_access_token_expires_at,
    flatten_claude_code_credentials_payload, looks_like_access_token,
    normalize_provider_import_tokens, normalize_provider_oauth_import_headers,
    normalize_single_import_tokens, provider_oauth_import_authorization_bearer_token,
    validate_claude_access_token_import,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde_json::json;

fn unsigned_jwt(payload: serde_json::Value) -> String {
    let header = json!({"alg": "none", "typ": "JWT"});
    let encode = |value: serde_json::Value| {
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(&value).expect("jwt json should serialize"))
    };
    format!("{}.{}.signature", encode(header), encode(payload))
}

#[test]
fn detects_plain_jwt_access_token() {
    let token = unsigned_jwt(json!({
        "iss": "https://auth.openai.com",
        "aud": ["https://api.openai.com/v1"],
        "exp": 2_000_000_000u64,
    }));

    assert!(looks_like_access_token(&token));
    let (refresh_token, access_token) = normalize_single_import_tokens(Some(&token), None);
    assert!(refresh_token.is_none());
    assert_eq!(access_token.as_deref(), Some(token.as_str()));
}

#[test]
fn rejects_jwt_with_many_extra_segments_without_collecting() {
    let token = unsigned_jwt(json!({"exp": 2_000_000_000u64}));
    let oversized = format!("{token}.{}", "x.".repeat(4096));
    assert!(!looks_like_access_token(&oversized));
}

#[test]
fn builds_codex_temporary_auth_config_from_access_token() {
    let token = unsigned_jwt(json!({
        "exp": 2_000_000_000u64,
        "https://api.openai.com/profile": {
            "email": "u@example.com"
        },
    }));

    let (auth_config, expires_at) =
        build_provider_access_token_import_auth_config("codex", &token, None, None, None);

    assert_eq!(expires_at, Some(2_000_000_000));
    assert_eq!(decode_access_token_expires_at(&token), Some(2_000_000_000));
    assert_eq!(auth_config.get("email"), Some(&json!("u@example.com")));
    assert_eq!(
        auth_config.get("access_token_import_temporary"),
        Some(&json!(true))
    );
    assert!(auth_config.get("refresh_token").is_none());
}

#[test]
fn builds_codex_auth_config_with_imported_expires_at_when_token_has_no_exp() {
    let token = unsigned_jwt(json!({
        "iss": "https://auth.openai.com",
        "aud": ["https://api.openai.com/v1"]
    }));

    let (auth_config, expires_at) = build_provider_access_token_import_auth_config(
        "codex",
        &token,
        None,
        Some(2_100_000_000),
        None,
    );

    assert_eq!(expires_at, Some(2_100_000_000));
    assert_eq!(
        auth_config.get("expires_at"),
        Some(&json!(2_100_000_000u64))
    );
}

#[test]
fn normalizes_import_header_overrides_for_auth_headers() {
    let headers = normalize_provider_oauth_import_headers(Some(&json!({
        "Authorization": " Bearer session-token ",
        "X-Feature": true,
        "Host": "evil.example",
        "X-Bad": "line\nbreak",
    })))
    .expect("headers should normalize");

    assert_eq!(
        headers.get("authorization"),
        Some(&"Bearer session-token".to_string())
    );
    assert_eq!(headers.get("x-feature"), Some(&"true".to_string()));
    assert!(!headers.contains_key("host"));
    assert!(!headers.contains_key("x-bad"));
}

#[test]
fn extracts_import_authorization_header_bearer_token() {
    let headers = normalize_provider_oauth_import_headers(Some(&json!({
        "Authorization": "Bearer at-session-token",
    })))
    .expect("headers should normalize");

    assert_eq!(
        provider_oauth_import_authorization_bearer_token(Some(&headers)).as_deref(),
        Some("at-session-token")
    );
}

#[test]
fn builds_chatgpt_web_temporary_auth_config_from_access_token() {
    let token = unsigned_jwt(json!({
        "exp": 2_000_000_000u64,
        "https://api.openai.com/profile": {
            "email": "image@example.com"
        },
        "https://api.openai.com/auth": {
            "chatgpt_account_id": "acct-image-123"
        },
    }));

    let (auth_config, expires_at) =
        build_provider_access_token_import_auth_config("chatgpt_web", &token, None, None, None);

    assert_eq!(expires_at, Some(2_000_000_000));
    assert_eq!(
        auth_config.get("provider_type"),
        Some(&json!("chatgpt_web"))
    );
    assert_eq!(auth_config.get("email"), Some(&json!("image@example.com")));
    assert_eq!(
        auth_config.get("account_id"),
        Some(&json!("acct-image-123"))
    );
    assert_eq!(
        auth_config.get("access_token_import_temporary"),
        Some(&json!(true))
    );
}

#[test]
fn normalize_grok_import_treats_opaque_session_as_access_token() {
    let (refresh_token, access_token) =
        normalize_provider_import_tokens("grok", Some("sso_session_token"), None);
    assert!(refresh_token.is_none());
    assert_eq!(access_token.as_deref(), Some("sso_session_token"));
}

#[test]
fn builds_grok_auth_config_from_session_token() {
    let (auth_config, expires_at) = build_provider_access_token_import_auth_config(
        "grok",
        "sso_session_token",
        None,
        Some(2_200_000_000),
        None,
    );

    assert_eq!(expires_at, Some(2_200_000_000));
    assert_eq!(
        auth_config.get("sso_token"),
        Some(&json!("sso_session_token"))
    );
    assert_eq!(auth_config.get("auth_method"), Some(&json!("sso_token")));
    assert_eq!(
        auth_config.get("expires_at"),
        Some(&json!(2_200_000_000u64))
    );
}

#[test]
fn normalize_xai_import_keeps_refresh_token_separate_from_api_key() {
    let (refresh_token, access_token) =
        normalize_provider_import_tokens("xai", Some("xai-refresh-token"), None);
    assert_eq!(refresh_token.as_deref(), Some("xai-refresh-token"));
    assert!(access_token.is_none());

    let (refresh_token, access_token) =
        normalize_provider_import_tokens("xai", None, Some("xai-api-key"));
    assert!(refresh_token.is_none());
    assert_eq!(access_token.as_deref(), Some("xai-api-key"));
}

#[test]
fn builds_xai_auth_config_from_api_key_and_oauth_tokens() {
    let (api_key_config, _) =
        build_provider_access_token_import_auth_config("xai", "xai-api-key", None, None, None);
    assert_eq!(api_key_config.get("auth_method"), Some(&json!("api_key")));
    assert_eq!(api_key_config.get("using_api"), Some(&json!(true)));

    let (oauth_config, _) = build_provider_access_token_import_auth_config(
        "xai",
        "xai-access-token",
        Some("xai-refresh-token"),
        None,
        None,
    );
    assert_eq!(oauth_config.get("auth_method"), Some(&json!("oauth")));
    assert_eq!(oauth_config.get("using_api"), Some(&json!(false)));
    assert_eq!(
        oauth_config.get("refresh_token"),
        Some(&json!("xai-refresh-token"))
    );
}

#[test]
fn flattens_only_claude_ai_oauth_credentials_and_converts_expiry_ms() {
    let mut payload = json!({
        "claudeAiOauth": {
            "accessToken": "sk-ant-oat01-access",
            "refreshToken": "sk-ant-ort01-refresh",
            "expiresAt": 2_100_000_000_123u64,
            "scopes": ["user:profile"],
            "subscriptionType": "pro",
            "rateLimitTier": "tier_1",
            "organizationUuid": "org-123"
        },
        "mcpOAuth": {
            "accessToken": "must-not-be-imported"
        }
    })
    .as_object()
    .cloned()
    .expect("payload should be an object");

    flatten_claude_code_credentials_payload(&mut payload);

    assert_eq!(
        payload.get("access_token"),
        Some(&json!("sk-ant-oat01-access"))
    );
    assert_eq!(
        payload.get("refresh_token"),
        Some(&json!("sk-ant-ort01-refresh"))
    );
    assert_eq!(payload.get("expires_at"), Some(&json!(2_100_000_000u64)));
    assert_eq!(payload.get("organization_uuid"), Some(&json!("org-123")));
    assert_ne!(
        payload.get("access_token"),
        Some(&json!("must-not-be-imported"))
    );
}

#[test]
fn validates_claude_access_token_prefix_and_future_expiry() {
    assert!(validate_claude_access_token_import(
        "sk-ant-oat01-access",
        Some(2_100_000_000),
        2_000_000_000,
    )
    .is_ok());
    assert!(validate_claude_access_token_import(
        "arbitrary-token",
        Some(2_100_000_000),
        2_000_000_000,
    )
    .is_err());
    assert!(validate_claude_access_token_import(
        "sk-ant-oat01-expired",
        Some(1_900_000_000),
        2_000_000_000,
    )
    .is_err());
}
