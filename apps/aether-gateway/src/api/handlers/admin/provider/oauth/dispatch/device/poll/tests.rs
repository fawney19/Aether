use super::admin_provider_oauth_device_session_matches_resolved_principal;
use crate::identity::GatewayAdminPrincipalContext;
use aether_data_runtime::repository::provider_oauth::StoredAdminProviderOAuthDeviceSession;

#[test]
fn kiro_social_key_name_preserves_email_and_auth_method() {
    assert_eq!(
        super::kiro_social_key_name(
            Some("  kiro_user@example.com  "),
            Some("Github"),
            Some("refresh-token-1"),
        ),
        "kiro_user@example.com (Github)"
    );
}

#[test]
fn kiro_social_key_name_without_email_uses_generic_account_prefix() {
    for email in [None, Some(""), Some("  ")] {
        assert_eq!(
            super::kiro_social_key_name(email, Some("Google"), Some("refresh-token-1")),
            "账号_154f43 (Google)"
        );
        assert_eq!(
            super::kiro_social_key_name(email, None, None),
            "账号_unknown (social)"
        );
    }
}

fn device_session() -> StoredAdminProviderOAuthDeviceSession {
    StoredAdminProviderOAuthDeviceSession {
        session_id: "device-session-1".to_string(),
        provider_id: "provider-1".to_string(),
        initiated_by_user_id: "admin-1".to_string(),
        initiated_by_session_id: Some("admin-session-1".to_string()),
        initiated_by_management_token_id: None,
        region: "us-east-1".to_string(),
        client_id: "client-1".to_string(),
        client_secret: "client-secret".to_string(),
        device_code: "device-code".to_string(),
        auth_type: None,
        social_provider: None,
        code_verifier: None,
        redirect_uri: None,
        machine_id: None,
        interval: 5,
        expires_at_unix_secs: 2,
        status: "pending".to_string(),
        proxy_node_id: None,
        created_at_unix_ms: 1,
        key_id: None,
        email: None,
        replaced: false,
        error_msg: None,
    }
}

fn principal(
    user_id: &str,
    session_id: Option<&str>,
    management_token_id: Option<&str>,
) -> GatewayAdminPrincipalContext {
    GatewayAdminPrincipalContext {
        user_id: user_id.to_string(),
        user_role: "admin".to_string(),
        session_id: session_id.map(ToOwned::to_owned),
        management_token_id: management_token_id.map(ToOwned::to_owned),
        management_token_permissions: None,
    }
}

#[test]
fn device_poll_session_is_bound_to_exact_admin_principal() {
    let session = device_session();
    let matching = principal("admin-1", Some("admin-session-1"), None);
    let wrong_user = principal("admin-2", Some("admin-session-1"), None);
    let wrong_session = principal("admin-1", Some("admin-session-2"), None);
    let wrong_authenticator = principal("admin-1", None, Some("token-1"));
    let unbound = principal("admin-1", None, None);

    assert!(
        admin_provider_oauth_device_session_matches_resolved_principal(&session, Some(&matching))
    );
    assert!(
        !admin_provider_oauth_device_session_matches_resolved_principal(
            &session,
            Some(&wrong_user)
        )
    );
    assert!(
        !admin_provider_oauth_device_session_matches_resolved_principal(
            &session,
            Some(&wrong_session)
        )
    );
    assert!(
        !admin_provider_oauth_device_session_matches_resolved_principal(
            &session,
            Some(&wrong_authenticator)
        )
    );
    assert!(
        !admin_provider_oauth_device_session_matches_resolved_principal(&session, Some(&unbound))
    );
    assert!(!admin_provider_oauth_device_session_matches_resolved_principal(&session, None));

    let mut token_session = session;
    token_session.initiated_by_session_id = None;
    token_session.initiated_by_management_token_id = Some("token-1".to_string());
    let matching_token = principal("admin-1", None, Some("token-1"));
    assert!(
        admin_provider_oauth_device_session_matches_resolved_principal(
            &token_session,
            Some(&matching_token)
        )
    );
}

#[test]
fn windsurf_browser_poll_callback_error_redacts_sensitive_values() {
    let detail = super::sanitize_windsurf_browser_poll_callback_error(
        "access_denied",
        "bad token devin-session-token$secret and apiKey sk-secret",
    );

    assert_eq!(detail, "access_denied: [REDACTED upstream error body]");
    assert!(!detail.contains("devin-session-token$secret"));
    assert!(!detail.contains("sk-secret"));
}
