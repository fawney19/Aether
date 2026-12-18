use super::{
    admin_provider_oauth_batch_contains_agent_identity,
    apply_admin_provider_oauth_batch_import_hints, parse_admin_provider_oauth_batch_import_entries,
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
fn ordinary_batch_guard_detects_agent_identity_in_all_json_shapes() {
    let single = json!({
        "auth_mode": "agentIdentity",
        "agent_runtime_id": "runtime-1",
        "agent_private_key": "private-key"
    });
    assert!(admin_provider_oauth_batch_contains_agent_identity(
        &single.to_string()
    ));
    assert!(admin_provider_oauth_batch_contains_agent_identity(
        &json!([{"refresh_token":"ordinary"}, single.clone()]).to_string()
    ));
    assert!(admin_provider_oauth_batch_contains_agent_identity(
        &format!("ordinary-token\n{}", single)
    ));
    assert!(admin_provider_oauth_batch_contains_agent_identity(
        &json!({
            "type": "sub2api-data",
            "accounts": [{"credentials": single.clone()}]
        })
        .to_string()
    ));
    assert!(!admin_provider_oauth_batch_contains_agent_identity(
        &json!([{"refresh_token":"ordinary"}]).to_string()
    ));
    assert!(!admin_provider_oauth_batch_contains_agent_identity(
        "ordinary-token"
    ));
}

#[test]
fn parses_access_token_only_entry() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "codex",
        r#"[{"accessToken":"at_1","expiresAt":2100000000,"accountId":"acc-1","email":"u@example.com"}]"#,
    );

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].refresh_token, None);
    assert_eq!(entries[0].access_token.as_deref(), Some("at_1"));
    assert_eq!(entries[0].export_access_token.as_deref(), Some("at_1"));
    assert_eq!(entries[0].expires_at, Some(2_100_000_000));
    assert_eq!(entries[0].account_id.as_deref(), Some("acc-1"));
    assert_eq!(entries[0].email.as_deref(), Some("u@example.com"));
}

#[test]
fn parses_claude_credentials_json_and_ignores_mcp_oauth() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "claude_code",
        r#"{
                "claudeAiOauth": {
                    "accessToken": "sk-ant-oat01-access",
                    "refreshToken": "sk-ant-ort01-refresh",
                    "expiresAt": 2100000000123,
                    "scopes": ["user:profile"],
                    "subscriptionType": "pro",
                    "rateLimitTier": "tier_1",
                    "organizationUuid": "org-123"
                },
                "mcpOAuth": {"accessToken": "must-not-be-imported"}
            }"#,
    );

    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].access_token.as_deref(),
        Some("sk-ant-oat01-access")
    );
    assert_eq!(
        entries[0].refresh_token.as_deref(),
        Some("sk-ant-ort01-refresh")
    );
    assert_eq!(entries[0].expires_at, Some(2_100_000_000));
    assert_eq!(entries[0].organization_uuid.as_deref(), Some("org-123"));
    assert_eq!(entries[0].scopes, Some(json!(["user:profile"])));
    assert_eq!(entries[0].subscription_type.as_deref(), Some("pro"));
    assert_eq!(entries[0].rate_limit_tier.as_deref(), Some("tier_1"));

    let ignored = parse_admin_provider_oauth_batch_import_entries(
        "claude_code",
        r#"{"mcpOAuth":{"accessToken":"must-not-be-imported"}}"#,
    );
    assert!(ignored.is_empty());
}

#[test]
fn preserves_codex_agent_identity_entry_without_access_token() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "codex",
        r#"{"auth_mode":"agentIdentity","agent_identity":{"agent_runtime_id":"runtime-1","agent_private_key":"not-validated-until-import"}}"#,
    );

    assert_eq!(entries.len(), 1);
    assert!(entries[0].refresh_token.is_none());
    assert!(entries[0].access_token.is_none());
    assert_eq!(
        entries[0]
            .raw_credentials
            .as_ref()
            .and_then(|value| value.get("auth_mode")),
        Some(&json!("agentIdentity"))
    );
}

#[test]
fn unwraps_sub2api_agent_identity_export_accounts() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "codex",
        r#"{
                "type":"sub2api-data",
                "version":1,
                "accounts":[
                    {
                        "name":"agent@example.com",
                        "platform":"openai",
                        "type":"oauth",
                        "credentials":{
                            "auth_mode":"agentIdentity",
                            "agent_runtime_id":"runtime-1",
                            "agent_private_key":"test-key",
                            "task_id":"task-1",
                            "chatgpt_account_id":"account-1"
                        },
                        "extra":{
                            "email":"agent@example.com",
                            "chatgpt_user_id":"user-1"
                        }
                    },
                    {
                        "name":"unrelated@example.com",
                        "platform":"anthropic",
                        "credentials":{"access_token":"ignored-token"}
                    }
                ]
            }"#,
    );

    assert_eq!(entries.len(), 1);
    assert!(entries[0].parse_error.is_none());
    assert!(entries[0].refresh_token.is_none());
    assert!(entries[0].access_token.is_none());
    let credentials = entries[0]
        .raw_credentials
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .expect("Agent Identity credentials should be preserved");
    assert_eq!(credentials.get("auth_mode"), Some(&json!("agentIdentity")));
    assert_eq!(
        credentials.get("account_name"),
        Some(&json!("agent@example.com"))
    );
    assert_eq!(credentials.get("email"), Some(&json!("agent@example.com")));
    assert_eq!(credentials.get("chatgpt_user_id"), Some(&json!("user-1")));
}

#[test]
fn parses_codex_import_header_overrides() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "codex",
        r#"[{"access_token":"jwt_access","headers":{"authorization":"Bearer session-1","chatgpt-account-id":"acc-1","host":"blocked.example"}}]"#,
    );

    assert_eq!(entries.len(), 1);
    let headers = entries[0]
        .request_headers
        .as_ref()
        .expect("headers should parse");
    assert_eq!(
        headers.get("authorization"),
        Some(&"Bearer session-1".to_string())
    );
    assert_eq!(
        headers.get("chatgpt-account-id"),
        Some(&"acc-1".to_string())
    );
    assert!(!headers.contains_key("host"));
}

#[test]
fn treats_import_authorization_header_as_session_access_token() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "codex",
        r#"[{"access_token":"jwt_access","headers":{"authorization":"Bearer session-1"}}]"#,
    );

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].access_token.as_deref(), Some("jwt_access"));
    assert_eq!(
        entries[0].export_access_token.as_deref(),
        Some("jwt_access")
    );

    let entries = parse_admin_provider_oauth_batch_import_entries(
        "codex",
        r#"[{"headers":{"authorization":"Bearer session-1"}}]"#,
    );

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].access_token.as_deref(), Some("session-1"));
    assert!(entries[0].export_access_token.is_none());
}

#[test]
fn applies_codex_import_header_overrides_to_auth_config() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "codex",
        r#"{"accessToken":"at_1","headers":{"Authorization":"Bearer session-1"}}"#,
    );
    let mut auth_config = serde_json::Map::new();

    apply_admin_provider_oauth_batch_import_hints("codex", &entries[0], &mut auth_config);

    assert_eq!(
        auth_config.get("headers"),
        Some(&json!({"authorization":"Bearer session-1"}))
    );
    assert_eq!(auth_config.get("access_token"), Some(&json!("at_1")));
}

#[test]
fn does_not_export_access_token_when_it_is_the_header_bearer() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "codex",
        r#"{"accessToken":"session-1","headers":{"Authorization":"Bearer session-1"}}"#,
    );
    let mut auth_config = serde_json::Map::new();

    apply_admin_provider_oauth_batch_import_hints("codex", &entries[0], &mut auth_config);

    assert!(entries[0].export_access_token.is_none());
    assert!(auth_config.get("access_token").is_none());
    assert_eq!(
        auth_config.get("headers"),
        Some(&json!({"authorization":"Bearer session-1"}))
    );
}

#[test]
fn does_not_export_access_token_from_refresh_token_payload() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "codex",
        r#"{"refreshToken":"refresh-1","accessToken":"refreshed-access"}"#,
    );
    let mut auth_config = serde_json::Map::new();

    apply_admin_provider_oauth_batch_import_hints("codex", &entries[0], &mut auth_config);

    assert_eq!(entries[0].refresh_token.as_deref(), Some("refresh-1"));
    assert_eq!(entries[0].access_token.as_deref(), Some("refreshed-access"));
    assert!(entries[0].export_access_token.is_none());
    assert!(auth_config.get("access_token").is_none());
}

#[test]
fn parses_common_chatgpt_web_json_aliases() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "chatgpt_web",
        r#"[{"session_token":"session-1","expired":"2030-01-01T00:00:00Z","chatgpt_account_id":"acc-1","chatgpt_plan_type":"plus"}]"#,
    );

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].refresh_token, None);
    assert_eq!(entries[0].access_token.as_deref(), Some("session-1"));
    assert_eq!(entries[0].expires_at, Some(1_893_456_000));
    assert_eq!(entries[0].account_id.as_deref(), Some("acc-1"));
    assert_eq!(entries[0].plan_type.as_deref(), Some("plus"));
}

#[test]
fn parses_plain_jwt_line_as_access_token() {
    let token = unsigned_jwt(json!({
        "iss": "https://auth.openai.com",
        "aud": ["https://api.openai.com/v1"],
        "exp": 2_000_000_000u64,
    }));

    let entries = parse_admin_provider_oauth_batch_import_entries("codex", &token);

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].refresh_token, None);
    assert_eq!(entries[0].access_token.as_deref(), Some(token.as_str()));
}

#[test]
fn parses_grok_jsonl_session_entries() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "grok",
        r#"{"sso_token":"sso-1","cf_clearance":"cf-1","pool_tier":"heavy","email":"grok@example.com","browser_profile":"chrome136"}"#,
    );

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].refresh_token, None);
    assert_eq!(entries[0].access_token.as_deref(), Some("sso-1"));
    assert_eq!(entries[0].cf_clearance.as_deref(), Some("cf-1"));
    assert_eq!(entries[0].pool_tier.as_deref(), Some("heavy"));
    assert_eq!(entries[0].email.as_deref(), Some("grok@example.com"));
    assert_eq!(entries[0].browser_profile.as_deref(), Some("chrome136"));
}

#[test]
fn parses_grok_token_alias_with_account_traits() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "grok",
        r#"[{"token":"sso-1","planType":"super","tier":"heavy","accountName":"Grok Heavy"}]"#,
    );

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].refresh_token, None);
    assert_eq!(entries[0].access_token.as_deref(), Some("sso-1"));
    assert_eq!(entries[0].plan_type.as_deref(), Some("super"));
    assert_eq!(entries[0].pool_tier.as_deref(), Some("heavy"));
    assert_eq!(entries[0].account_name.as_deref(), Some("Grok Heavy"));
}

#[test]
fn parses_grok_plain_line_as_session_token() {
    let entries = parse_admin_provider_oauth_batch_import_entries("grok", "opaque-sso-token");

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].refresh_token, None);
    assert_eq!(entries[0].access_token.as_deref(), Some("opaque-sso-token"));
}

#[test]
fn parses_grok_cookie_line_as_session_metadata() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "grok",
        "i18nextLng=zh; cf_clearance=cf-1; sso-rw=rw-1; sso=sso-1; x-userid=user-1",
    );

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].refresh_token, None);
    assert_eq!(entries[0].access_token.as_deref(), Some("sso-1"));
    assert_eq!(entries[0].sso_rw_token.as_deref(), Some("rw-1"));
    assert_eq!(
        entries[0].cf_cookies.as_deref(),
        Some("i18nextLng=zh; cf_clearance=cf-1; x-userid=user-1")
    );
    assert_eq!(entries[0].cf_clearance.as_deref(), Some("cf-1"));
    assert_eq!(entries[0].user_id.as_deref(), Some("user-1"));
}

#[test]
fn parses_grok_cookie_object_as_session_metadata() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "grok",
        r#"[{"cookie":"cf_clearance=cf-1; sso-rw=rw-1; sso=sso-1; x-userid=user-1","tier":"heavy"}]"#,
    );

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].refresh_token, None);
    assert_eq!(entries[0].access_token.as_deref(), Some("sso-1"));
    assert_eq!(entries[0].sso_rw_token.as_deref(), Some("rw-1"));
    assert_eq!(
        entries[0].cf_cookies.as_deref(),
        Some("cf_clearance=cf-1; x-userid=user-1")
    );
    assert_eq!(entries[0].cf_clearance.as_deref(), Some("cf-1"));
    assert_eq!(entries[0].user_id.as_deref(), Some("user-1"));
    assert_eq!(entries[0].pool_tier.as_deref(), Some("heavy"));
}

#[test]
fn parses_gemini_cli_project_id_hint() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "gemini_cli",
        r#"[{"refresh_token":"rt-1","projectId":"project-gemini-cli-1","planType":"free"}]"#,
    );

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].refresh_token.as_deref(), Some("rt-1"));
    assert_eq!(
        entries[0].project_id.as_deref(),
        Some("project-gemini-cli-1")
    );
    assert_eq!(entries[0].plan_type.as_deref(), Some("free"));
}

#[test]
fn applies_gemini_cli_project_id_hint_to_auth_config() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "gemini_cli",
        r#"{"refreshToken":"rt-1","cloudaicompanionProject":{"id":"project-gemini-cli-2"}}"#,
    );
    let mut auth_config = serde_json::Map::new();

    apply_admin_provider_oauth_batch_import_hints("gemini_cli", &entries[0], &mut auth_config);

    assert_eq!(
        auth_config.get("project_id"),
        Some(&json!("project-gemini-cli-2"))
    );
}

#[test]
fn applies_antigravity_project_and_user_agent_hints_to_auth_config() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "antigravity",
        r#"{"refreshToken":"rt-1","email":"anti@example.com","cloudaicompanionProject":{"id":"project-antigravity-2"},"userAgent":"antigravity"}"#,
    );
    let mut auth_config = serde_json::Map::new();

    apply_admin_provider_oauth_batch_import_hints("antigravity", &entries[0], &mut auth_config);

    assert_eq!(
        auth_config.get("project_id"),
        Some(&json!("project-antigravity-2"))
    );
    assert_eq!(auth_config.get("user_agent"), Some(&json!("antigravity")));
    assert_eq!(auth_config.get("email"), Some(&json!("anti@example.com")));
}

#[test]
fn antigravity_batch_import_keeps_json_email_for_key_naming() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "antigravity",
        r#"{"access_token":"at-1","refresh_token":"rt-1","email":"anti@example.com","project_id":"project-antigravity-3","type":"antigravity"}"#,
    );
    // Simulate Google's refresh-token response, which carries no email.
    let mut auth_config = json!({
        "provider_type": "antigravity",
        "refresh_token": "rt-1",
    })
    .as_object()
    .cloned()
    .expect("auth config should be an object");

    apply_admin_provider_oauth_batch_import_hints("antigravity", &entries[0], &mut auth_config);

    assert_eq!(auth_config.get("email"), Some(&json!("anti@example.com")));
    assert_eq!(
        super::super::super::helpers::admin_provider_oauth_key_name_from_auth_config(
            "antigravity",
            &auth_config,
            Some(0),
        ),
        "anti@example.com"
    );
}

#[test]
fn parses_windsurf_json_credentials_for_native_import() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "windsurf",
        r#"[
                {"api_key":"devin-session-token$abc","email":"a@example.com"},
                {"token":"firebase-id-token","name":"Browser Login"},
                {"email":"b@example.com","password":"secret"},
                {"access_token":"devin-session-token$alias","email":"c@example.com"}
            ]"#,
    );

    assert_eq!(entries.len(), 4);
    assert_eq!(
        entries[0].refresh_token.as_deref(),
        Some("devin-session-token$abc")
    );
    assert_eq!(entries[0].email.as_deref(), Some("a@example.com"));
    assert_eq!(
        entries[0]
            .raw_credentials
            .as_ref()
            .and_then(|value| value.get("api_key")),
        Some(&json!("devin-session-token$abc"))
    );
    assert_eq!(
        entries[1]
            .raw_credentials
            .as_ref()
            .and_then(|value| value.get("token")),
        Some(&json!("firebase-id-token"))
    );
    assert_eq!(
        entries[2]
            .raw_credentials
            .as_ref()
            .and_then(|value| value.get("password")),
        Some(&json!("secret"))
    );
    assert_eq!(
        entries[3].access_token.as_deref(),
        Some("devin-session-token$alias")
    );
}

#[test]
fn parses_windsurf_json_lines_credentials_for_native_import() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "windsurf",
        r#"{"api_key":"devin-session-token$abc","email":"a@example.com"}
{"token":"firebase-id-token","name":"Browser Login"}
{"email":"b@example.com","password":"secret"}"#,
    );

    assert_eq!(entries.len(), 3);
    assert_eq!(
        entries[0]
            .raw_credentials
            .as_ref()
            .and_then(|value| value.get("api_key")),
        Some(&json!("devin-session-token$abc"))
    );
    assert_eq!(
        entries[1]
            .raw_credentials
            .as_ref()
            .and_then(|value| value.get("token")),
        Some(&json!("firebase-id-token"))
    );
    assert_eq!(
        entries[2]
            .raw_credentials
            .as_ref()
            .and_then(|value| value.get("password")),
        Some(&json!("secret"))
    );
}

#[test]
fn invalid_json_line_is_parse_error_not_token() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "windsurf",
        r#"{"email":"b@example.com","password":"secret""#,
    );

    assert_eq!(entries.len(), 1);
    assert!(entries[0].parse_error.is_some());
    assert!(entries[0].refresh_token.is_none());
    assert!(entries[0].access_token.is_none());
    assert!(entries[0].raw_credentials.is_none());
}

#[test]
fn json_like_line_after_token_is_parse_error_not_token() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "windsurf",
        "devin-session-token$abc\n[not-json",
    );

    assert_eq!(entries.len(), 2);
    assert!(entries[0].parse_error.is_none());
    assert_eq!(
        entries[0].refresh_token.as_deref(),
        Some("devin-session-token$abc")
    );
    assert!(entries[1].parse_error.is_some());
    assert!(entries[1].refresh_token.is_none());
    assert!(entries[1].access_token.is_none());
    assert!(entries[1].raw_credentials.is_none());
}

#[test]
fn parses_xai_api_key_json_and_raw_lines_as_access_token() {
    let entries = parse_admin_provider_oauth_batch_import_entries(
        "xai",
        r#"{"api_key":"xai-api-key","email":"a@x.ai"}
{"refresh_token":"xai-refresh"}
xai-raw-api-key"#,
    );

    assert_eq!(entries.len(), 3);
    assert!(entries[0].refresh_token.is_none());
    assert_eq!(entries[0].access_token.as_deref(), Some("xai-api-key"));
    assert_eq!(entries[0].email.as_deref(), Some("a@x.ai"));
    assert_eq!(entries[1].refresh_token.as_deref(), Some("xai-refresh"));
    assert!(entries[1].access_token.is_none());
    assert!(entries[2].refresh_token.is_none());
    assert_eq!(entries[2].access_token.as_deref(), Some("xai-raw-api-key"));
}
