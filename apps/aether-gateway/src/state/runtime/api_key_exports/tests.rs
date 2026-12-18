use std::sync::Arc;

use aether_data_runtime::repository::auth::{
    AuthApiKeyLookupKey, AuthApiKeyReadRepository, CreateUserApiKeyRecord,
    InMemoryAuthApiKeySnapshotRepository, StoredAuthApiKeySnapshot,
};
use aether_data_runtime::repository::users::StoredUserAuthRecord;

use crate::data::GatewayDataState;
use crate::AppState;

fn authoritative_user(user_id: &str, is_active: bool, is_deleted: bool) -> StoredUserAuthRecord {
    StoredUserAuthRecord::new(
        user_id.to_string(),
        Some(format!("{user_id}@example.com")),
        true,
        format!("owner-{user_id}"),
        Some("server-managed-password-hash".to_string()),
        "admin".to_string(),
        "oauth".to_string(),
        Some(serde_json::json!(["openai"])),
        Some(serde_json::json!(["openai:chat"])),
        Some(serde_json::json!(["gpt-5"])),
        is_active,
        is_deleted,
        None,
        None,
    )
    .expect("authoritative user should build")
    .with_security_version(41)
    .expect("security version should be valid")
}

fn create_record(user_id: &str, api_key_id: &str) -> CreateUserApiKeyRecord {
    CreateUserApiKeyRecord {
        user_id: user_id.to_string(),
        api_key_id: api_key_id.to_string(),
        key_hash: format!("hash-{api_key_id}"),
        key_encrypted: Some(format!("encrypted-{api_key_id}")),
        name: Some("first key".to_string()),
        allowed_providers: Some(vec!["anthropic".to_string()]),
        allowed_api_formats: None,
        allowed_models: None,
        ip_rules: None,
        rate_limit: 0,
        concurrent_limit: None,
        force_capabilities: None,
        feature_settings: None,
        is_active: true,
        expires_at_unix_secs: None,
        auto_delete_on_expiry: false,
        total_requests: 0,
        total_tokens: 0,
        total_cost_usd: 0.0,
    }
}

fn state_with_users<I>(repository: Arc<InMemoryAuthApiKeySnapshotRepository>, users: I) -> AppState
where
    I: IntoIterator<Item = StoredUserAuthRecord>,
{
    AppState::new()
        .expect("gateway state should build")
        .with_data_state_for_tests(GatewayDataState::with_auth_api_key_repository_for_tests(
            repository,
        ))
        .with_auth_users_for_tests(users)
}

#[tokio::test]
async fn test_gateway_first_user_key_requires_authoritative_active_owner() {
    let unknown_repository = Arc::new(InMemoryAuthApiKeySnapshotRepository::default());
    let unknown_state = state_with_users(
        Arc::clone(&unknown_repository),
        Vec::<StoredUserAuthRecord>::new(),
    );
    assert!(unknown_state
        .create_user_api_key(create_record("missing-user", "missing-key"))
        .await
        .expect("unknown owner creation should resolve")
        .is_none());
    assert!(unknown_repository
        .find_api_key_snapshot(AuthApiKeyLookupKey::ApiKeyId("missing-key"))
        .await
        .expect("unknown key lookup should resolve")
        .is_none());

    for (user_id, is_active, is_deleted) in [
        ("inactive-user", false, false),
        ("deleted-user", true, true),
    ] {
        let repository = Arc::new(InMemoryAuthApiKeySnapshotRepository::default());
        let state = state_with_users(
            Arc::clone(&repository),
            [authoritative_user(user_id, is_active, is_deleted)],
        );
        let api_key_id = format!("{user_id}-key");
        assert!(state
            .create_user_api_key(create_record(user_id, &api_key_id))
            .await
            .expect("ineligible owner creation should resolve")
            .is_none());
        assert!(repository
            .find_api_key_snapshot(AuthApiKeyLookupKey::ApiKeyId(&api_key_id))
            .await
            .expect("ineligible key lookup should resolve")
            .is_none());
    }
}

#[tokio::test]
async fn test_gateway_first_user_key_syncs_owner_without_mutating_authority() {
    let stale_owner = StoredAuthApiKeySnapshot::new(
        "active-user".to_string(),
        "request-derived-owner".to_string(),
        None,
        "user".to_string(),
        "local".to_string(),
        false,
        false,
        None,
        None,
        None,
        "ignored-owner-fixture".to_string(),
        None,
        true,
        false,
        false,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("stale owner fixture should build");
    let repository = Arc::new(
        InMemoryAuthApiKeySnapshotRepository::default().with_owner_snapshots([stale_owner]),
    );
    let authoritative = authoritative_user("active-user", true, false);
    let state = state_with_users(Arc::clone(&repository), [authoritative.clone()]);

    state
        .create_user_api_key(create_record("active-user", "active-key"))
        .await
        .expect("active owner creation should resolve")
        .expect("active authoritative owner should allow its first key");

    let snapshot = repository
        .find_api_key_snapshot(AuthApiKeyLookupKey::ApiKeyId("active-key"))
        .await
        .expect("created key lookup should resolve")
        .expect("created key should exist");
    assert_eq!(snapshot.user_role, "admin");
    assert!(snapshot.user_is_active);
    assert!(!snapshot.user_is_deleted);
    assert_eq!(
        snapshot.user_allowed_providers,
        Some(vec!["openai".to_string()])
    );
    assert_eq!(
        snapshot.api_key_allowed_providers,
        Some(vec!["anthropic".to_string()])
    );

    let unchanged = state
        .find_user_auth_by_id("active-user")
        .await
        .expect("authoritative owner lookup should resolve")
        .expect("authoritative owner should remain");
    assert_eq!(unchanged, authoritative);
    assert_eq!(unchanged.role, authoritative.role);
    assert_eq!(unchanged.is_active, authoritative.is_active);
    assert_eq!(unchanged.is_deleted, authoritative.is_deleted);
    assert_eq!(unchanged.security_version, 41);
}
