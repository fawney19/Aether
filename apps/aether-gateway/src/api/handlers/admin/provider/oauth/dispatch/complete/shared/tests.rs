use super::admin_provider_oauth_state_matches_resolved_principal;
use crate::identity::GatewayAdminPrincipalContext;
use aether_data_runtime::repository::provider_oauth::StoredAdminProviderOAuthState;

fn state() -> StoredAdminProviderOAuthState {
    StoredAdminProviderOAuthState {
        nonce: "a".repeat(64),
        key_id: "key-1".to_string(),
        provider_id: "provider-1".to_string(),
        provider_type: "codex".to_string(),
        pkce_verifier: Some("verifier".to_string()),
        expected_encrypted_auth_config: None,
        initiated_by_user_id: "admin-1".to_string(),
        initiated_by_session_id: Some("session-1".to_string()),
        initiated_by_management_token_id: None,
        created_at: 1,
    }
}

fn principal(user_id: &str, session_id: Option<&str>) -> GatewayAdminPrincipalContext {
    GatewayAdminPrincipalContext {
        user_id: user_id.to_string(),
        user_role: "admin".to_string(),
        session_id: session_id.map(ToOwned::to_owned),
        management_token_id: None,
        management_token_permissions: None,
    }
}

#[test]
fn provider_oauth_state_is_bound_to_exact_admin_session() {
    let state = state();
    let matching = principal("admin-1", Some("session-1"));
    let wrong_user = principal("admin-2", Some("session-1"));
    let wrong_session = principal("admin-1", Some("session-2"));

    assert!(admin_provider_oauth_state_matches_resolved_principal(
        &state,
        Some(&matching)
    ));
    assert!(!admin_provider_oauth_state_matches_resolved_principal(
        &state,
        Some(&wrong_user)
    ));
    assert!(!admin_provider_oauth_state_matches_resolved_principal(
        &state,
        Some(&wrong_session)
    ));
    assert!(!admin_provider_oauth_state_matches_resolved_principal(
        &state, None
    ));
}
