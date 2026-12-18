use super::{
    provider_active_api_formats, provider_key_auth_config_is_agent_identity,
    provider_key_auth_config_uses_header_authorization, provider_key_auth_semantics,
    provider_key_can_export_oauth, provider_key_can_refresh_oauth,
    provider_key_configured_api_formats, provider_key_effective_api_formats,
    provider_key_inherits_provider_api_formats, ProviderKeyCredentialKind,
    ProviderKeyRuntimeAuthKind,
};
use aether_data_contracts::repository::provider_catalog::{
    StoredProviderCatalogEndpoint, StoredProviderCatalogKey,
};
use serde_json::json;

fn sample_key(auth_type: &str) -> StoredProviderCatalogKey {
    StoredProviderCatalogKey::new(
        "key-1".to_string(),
        "provider-1".to_string(),
        "key-1".to_string(),
        auth_type.to_string(),
        None,
        true,
    )
    .expect("key should build")
}

fn sample_endpoint(api_format: &str, is_active: bool) -> StoredProviderCatalogEndpoint {
    let mut endpoint = StoredProviderCatalogEndpoint::new(
        format!("endpoint-{api_format}"),
        "provider-1".to_string(),
        api_format.to_string(),
        None,
        None,
        true,
    )
    .expect("endpoint should build");
    endpoint.is_active = is_active;
    endpoint.base_url = "https://example.invalid".to_string();
    endpoint
}

#[test]
fn recognizes_oauth_managed_key() {
    let semantics = provider_key_auth_semantics(&sample_key("oauth"), "codex");

    assert!(semantics.oauth_managed());
    assert_eq!(
        semantics.credential_kind(),
        ProviderKeyCredentialKind::OAuthSession
    );
    assert_eq!(
        semantics.runtime_auth_kind(),
        ProviderKeyRuntimeAuthKind::Bearer
    );
}

#[test]
fn recognizes_chatgpt_web_oauth_as_bearer_runtime() {
    let semantics = provider_key_auth_semantics(&sample_key("oauth"), "chatgpt_web");

    assert!(semantics.oauth_managed());
    assert_eq!(
        semantics.credential_kind(),
        ProviderKeyCredentialKind::OAuthSession
    );
    assert_eq!(
        semantics.runtime_auth_kind(),
        ProviderKeyRuntimeAuthKind::Bearer
    );
}

#[test]
fn recognizes_grok_oauth_session_as_managed_without_bearer_runtime() {
    let mut key = sample_key("oauth");
    key.encrypted_auth_config = Some(r#"{"sso_token":"abc"}"#.to_string());

    let semantics = provider_key_auth_semantics(&key, "grok");
    assert!(semantics.oauth_managed());
    assert_eq!(
        semantics.credential_kind(),
        ProviderKeyCredentialKind::OAuthSession
    );
    assert_eq!(
        semantics.runtime_auth_kind(),
        ProviderKeyRuntimeAuthKind::Unknown
    );
}

#[test]
fn recognizes_windsurf_oauth_as_bearer_runtime() {
    let semantics = provider_key_auth_semantics(&sample_key("oauth"), "windsurf");

    assert!(semantics.oauth_managed());
    assert!(!semantics.can_refresh_oauth());
    assert_eq!(
        semantics.credential_kind(),
        ProviderKeyCredentialKind::OAuthSession
    );
    assert_eq!(
        semantics.runtime_auth_kind(),
        ProviderKeyRuntimeAuthKind::Bearer
    );
}

#[test]
fn recognizes_xai_oauth_as_bearer_runtime() {
    let semantics = provider_key_auth_semantics(&sample_key("oauth"), "xai");

    assert!(semantics.oauth_managed());
    assert!(semantics.can_refresh_oauth());
    assert_eq!(
        semantics.credential_kind(),
        ProviderKeyCredentialKind::OAuthSession
    );
    assert_eq!(
        semantics.runtime_auth_kind(),
        ProviderKeyRuntimeAuthKind::Bearer
    );
}

#[test]
fn refresh_capability_requires_stored_refresh_token() {
    let semantics = provider_key_auth_semantics(&sample_key("oauth"), "codex");

    assert!(!provider_key_can_refresh_oauth(
        semantics,
        "codex",
        json!({
            "access_token": "access-token",
            "access_token_import_temporary": true
        })
        .as_object()
    ));
    assert!(!provider_key_can_refresh_oauth(
        semantics,
        "codex",
        json!({ "refresh_token": "   " }).as_object()
    ));
    assert!(provider_key_can_refresh_oauth(
        semantics,
        "codex",
        json!({ "refresh_token": "refresh-token" }).as_object()
    ));
    assert!(provider_key_can_refresh_oauth(
        provider_key_auth_semantics(&sample_key("oauth"), "antigravity"),
        "antigravity",
        json!({ "refreshToken": "legacy-refresh-token" }).as_object()
    ));
    assert!(provider_key_can_refresh_oauth(
        semantics,
        "codex",
        json!({
            "auth_mode": "agentIdentity",
            "agent_runtime_id": "runtime-1",
            "agent_private_key": "private-key-present"
        })
        .as_object()
    ));
}

#[test]
fn detects_oauth_header_authorization_in_auth_config() {
    assert!(provider_key_auth_config_uses_header_authorization(
        json!({
            "headers": {
                "Authorization": "Bearer imported-session"
            }
        })
        .as_object()
    ));
    assert!(!provider_key_auth_config_uses_header_authorization(
        json!({
            "headers": {
                "authorization": "   "
            }
        })
        .as_object()
    ));
}

#[test]
fn detects_codex_agent_identity_auth_config() {
    let config = json!({
        "auth_mode": "agentIdentity",
        "agent_runtime_id": "runtime-1",
        "agent_private_key": "base64-private-key",
        "task_id": "task-1"
    });

    assert!(provider_key_auth_config_is_agent_identity(
        "codex",
        config.as_object()
    ));
    assert!(!provider_key_auth_config_is_agent_identity(
        "openai",
        config.as_object()
    ));
    assert!(!provider_key_auth_config_is_agent_identity(
        "codex",
        json!({ "refresh_token": "refresh-token" }).as_object()
    ));
}

#[test]
fn agent_identity_is_not_exportable_through_generic_oauth_export() {
    let semantics = provider_key_auth_semantics(&sample_key("oauth"), "codex");
    let agent_identity = json!({
        "auth_mode": "agentIdentity",
        "agent_runtime_id": "runtime-1",
        "agent_private_key": "base64-private-key",
        "task_id": "task-1"
    });

    assert!(!provider_key_can_export_oauth(
        semantics,
        "codex",
        agent_identity.as_object()
    ));
    assert!(provider_key_can_export_oauth(
        semantics,
        "codex",
        json!({ "refresh_token": "refresh-token" }).as_object()
    ));
}

#[test]
fn recognizes_legacy_kiro_bearer_key_with_auth_config_as_oauth_managed() {
    let mut key = sample_key("bearer");
    key.encrypted_auth_config = Some("ciphertext".to_string());

    let semantics = provider_key_auth_semantics(&key, "kiro");

    assert!(semantics.oauth_managed());
    assert_eq!(
        semantics.credential_kind(),
        ProviderKeyCredentialKind::OAuthSession
    );
    assert_eq!(
        semantics.runtime_auth_kind(),
        ProviderKeyRuntimeAuthKind::Bearer
    );
}

#[test]
fn keeps_plain_bearer_key_as_raw_secret() {
    let semantics = provider_key_auth_semantics(&sample_key("bearer"), "kiro");

    assert!(!semantics.oauth_managed());
    assert_eq!(
        semantics.credential_kind(),
        ProviderKeyCredentialKind::RawSecret
    );
    assert_eq!(
        semantics.runtime_auth_kind(),
        ProviderKeyRuntimeAuthKind::Bearer
    );
}

#[test]
fn recognizes_service_account_key() {
    let semantics = provider_key_auth_semantics(&sample_key("service_account"), "vertex_ai");

    assert!(!semantics.oauth_managed());
    assert_eq!(
        semantics.credential_kind(),
        ProviderKeyCredentialKind::ServiceAccount
    );
    assert_eq!(
        semantics.runtime_auth_kind(),
        ProviderKeyRuntimeAuthKind::ServiceAccount
    );
}

#[test]
fn deduplicates_active_provider_api_formats() {
    let endpoints = vec![
        sample_endpoint("openai:responses", true),
        sample_endpoint("openai:image", true),
        sample_endpoint("openai:responses", true),
        sample_endpoint("openai:responses:compact", false),
    ];

    assert_eq!(
        provider_active_api_formats(&endpoints),
        vec!["openai:responses".to_string(), "openai:image".to_string()]
    );
}

#[test]
fn fixed_oauth_key_with_null_formats_inherits_provider_formats() {
    let key = sample_key("oauth");
    let endpoints = vec![
        sample_endpoint("openai:responses", true),
        sample_endpoint("openai:image", true),
    ];

    assert!(provider_key_inherits_provider_api_formats(&key, "codex"));
    assert_eq!(
        provider_key_effective_api_formats(&key, "codex", &endpoints),
        vec!["openai:responses".to_string(), "openai:image".to_string()]
    );
}

#[test]
fn fixed_oauth_key_with_legacy_explicit_formats_still_inherits_provider_formats() {
    let mut key = sample_key("oauth");
    key.api_formats = Some(json!(["openai:responses:compact"]));
    let endpoints = vec![
        sample_endpoint("openai:responses", true),
        sample_endpoint("openai:image", true),
    ];

    assert!(provider_key_inherits_provider_api_formats(&key, "codex"));
    assert_eq!(
        provider_key_effective_api_formats(&key, "codex", &endpoints),
        vec!["openai:responses".to_string(), "openai:image".to_string()]
    );
}

#[test]
fn configured_kiro_bearer_key_inherits_provider_formats() {
    let mut key = sample_key("bearer");
    key.encrypted_auth_config = Some("encrypted-auth-config".to_string());
    key.api_formats = Some(json!(["openai:responses:compact"]));
    let endpoints = vec![
        sample_endpoint("claude:messages", true),
        sample_endpoint("openai:chat", true),
    ];

    assert!(provider_key_inherits_provider_api_formats(&key, "kiro"));
    assert_eq!(
        provider_key_effective_api_formats(&key, "kiro", &endpoints),
        vec!["claude:messages".to_string(), "openai:chat".to_string()]
    );
}

#[test]
fn explicit_formats_do_not_inherit_for_non_fixed_key() {
    let mut key = sample_key("oauth");
    key.api_formats = Some(json!(["openai:responses:compact"]));
    let endpoints = vec![
        sample_endpoint("openai:responses", true),
        sample_endpoint("openai:image", true),
    ];

    assert!(!provider_key_inherits_provider_api_formats(&key, "openai"));
    assert_eq!(
        provider_key_configured_api_formats(&key),
        vec!["openai:responses:compact".to_string()]
    );
    assert_eq!(
        provider_key_effective_api_formats(&key, "openai", &endpoints),
        vec!["openai:responses:compact".to_string()]
    );
}
