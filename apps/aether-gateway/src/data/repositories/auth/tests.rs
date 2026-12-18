use std::sync::Arc;

use super::*;
use aether_data_runtime::repository::auth::{
    InMemoryAuthApiKeySnapshotRepository, StoredAuthApiKeyExportRecord, StoredAuthApiKeySnapshot,
};
use aether_data_runtime::repository::users::{
    InMemoryUserReadRepository, StoredUserAuthRecord, StoredUserGroup, UpsertUserGroupRecord,
    UserReadRepository,
};
use aether_data_runtime::repository::wallet::{
    InMemoryWalletRepository, WalletLookupKey, WalletReadRepository,
};

use crate::data::GatewayDataState;

fn sample_snapshot(api_key_id: &str, user_id: &str) -> StoredAuthApiKeySnapshot {
    sample_snapshot_with_role(api_key_id, user_id, "user")
}

#[test]
fn auth_user_wallet_owner_contract_rejects_cross_owner_rows() {
    let user_wallet = StoredWalletSnapshot::new(
        "user-wallet".to_string(),
        Some("user-1".to_string()),
        None,
        0.0,
        0.0,
        "finite".to_string(),
        "USD".to_string(),
        "active".to_string(),
        0.0,
        0.0,
        0.0,
        0.0,
        1,
    )
    .expect("wallet should build");
    let api_key_wallet = StoredWalletSnapshot::new(
        "api-key-wallet".to_string(),
        None,
        Some("key-1".to_string()),
        0.0,
        0.0,
        "finite".to_string(),
        "USD".to_string(),
        "active".to_string(),
        0.0,
        0.0,
        0.0,
        0.0,
        1,
    )
    .expect("wallet should build");
    let other_user_wallet = StoredWalletSnapshot::new(
        "other-user-wallet".to_string(),
        Some("user-2".to_string()),
        None,
        0.0,
        0.0,
        "finite".to_string(),
        "USD".to_string(),
        "active".to_string(),
        0.0,
        0.0,
        0.0,
        0.0,
        1,
    )
    .expect("wallet should build");

    assert!(auth_user_wallet_matches(&user_wallet, "user-1"));
    assert!(!auth_user_wallet_matches(&user_wallet, "user-2"));
    assert!(!auth_user_wallet_matches(&api_key_wallet, "user-1"));
    assert!(!auth_user_wallet_matches(&other_user_wallet, "user-1"));
}

#[tokio::test]
async fn provisioning_rollback_removes_initial_wallet_before_user() {
    let now = chrono::Utc::now();
    let user = StoredUserAuthRecord::new(
        "provisional-user".to_string(),
        Some("provisional@example.com".to_string()),
        true,
        "provisional".to_string(),
        Some("$2b$12$4qL4tdcsFwVaDTw5Ck3xzu8GpNdre56DiNR6Dnw7t6gCXaEnqAe7G".to_string()),
        "user".to_string(),
        "local".to_string(),
        None,
        None,
        None,
        true,
        false,
        Some(now),
        None,
    )
    .expect("user should build");
    let user_repository = Arc::new(InMemoryUserReadRepository::seed_auth_users([user]));
    let wallet_repository = Arc::new(InMemoryWalletRepository::default());
    let wallet = wallet_repository
        .initialize_auth_user_wallet("provisional-user", 10.0, false)
        .await
        .expect("wallet should initialize")
        .expect("wallet should exist");
    let state = GatewayDataState::with_user_and_wallet_for_tests(
        user_repository.clone(),
        wallet_repository.clone(),
    );

    assert!(state
        .rollback_provisional_auth_user_with_wallet("provisional-user", Some(wallet.id.as_str()),)
        .await
        .expect("rollback should succeed"));
    assert!(user_repository
        .find_user_auth_by_id("provisional-user")
        .await
        .expect("user lookup should succeed")
        .is_none());
    assert!(wallet_repository
        .find(WalletLookupKey::UserId("provisional-user"))
        .await
        .expect("wallet lookup should succeed")
        .is_none());
}

#[tokio::test]
async fn provisioning_rollback_preserves_user_when_wallet_has_financial_activity() {
    let now = chrono::Utc::now();
    let user = StoredUserAuthRecord::new(
        "active-user".to_string(),
        Some("active@example.com".to_string()),
        true,
        "active-user".to_string(),
        Some("$2b$12$4qL4tdcsFwVaDTw5Ck3xzu8GpNdre56DiNR6Dnw7t6gCXaEnqAe7G".to_string()),
        "user".to_string(),
        "local".to_string(),
        None,
        None,
        None,
        true,
        false,
        Some(now),
        None,
    )
    .expect("user should build");
    let wallet = StoredWalletSnapshot::new(
        "active-wallet".to_string(),
        Some("active-user".to_string()),
        None,
        1.0,
        0.0,
        "finite".to_string(),
        "USD".to_string(),
        "active".to_string(),
        1.0,
        0.0,
        0.0,
        0.0,
        now.timestamp(),
    )
    .expect("wallet should build");
    let user_repository = Arc::new(InMemoryUserReadRepository::seed_auth_users([user]));
    let wallet_repository = Arc::new(InMemoryWalletRepository::seed([wallet]));
    let state = GatewayDataState::with_user_and_wallet_for_tests(
        user_repository.clone(),
        wallet_repository.clone(),
    );

    let error = state
        .rollback_provisional_auth_user_with_wallet("active-user", Some("active-wallet"))
        .await
        .expect_err("financial activity must block provisioning rollback");
    assert!(matches!(error, DataLayerError::UnexpectedValue(_)));
    assert!(user_repository
        .find_user_auth_by_id("active-user")
        .await
        .expect("user lookup should succeed")
        .is_some());
    assert!(wallet_repository
        .find(WalletLookupKey::UserId("active-user"))
        .await
        .expect("wallet lookup should succeed")
        .is_some());
}

#[tokio::test]
async fn provisioning_rollback_removes_user_when_wallet_is_confirmed_absent() {
    let now = chrono::Utc::now();
    let user = StoredUserAuthRecord::new(
        "no-wallet-user".to_string(),
        Some("no-wallet@example.com".to_string()),
        true,
        "no-wallet-user".to_string(),
        Some("$2b$12$4qL4tdcsFwVaDTw5Ck3xzu8GpNdre56DiNR6Dnw7t6gCXaEnqAe7G".to_string()),
        "user".to_string(),
        "local".to_string(),
        None,
        None,
        None,
        true,
        false,
        Some(now),
        None,
    )
    .expect("user should build");
    let user_repository = Arc::new(InMemoryUserReadRepository::seed_auth_users([user]));
    let wallet_repository = Arc::new(InMemoryWalletRepository::default());
    let state = GatewayDataState::with_user_and_wallet_for_tests(
        user_repository.clone(),
        wallet_repository,
    );

    assert!(state
        .rollback_provisional_auth_user("no-wallet-user")
        .await
        .expect("confirmed wallet absence should allow rollback"));
    assert!(user_repository
        .find_user_auth_by_id("no-wallet-user")
        .await
        .expect("user lookup should succeed")
        .is_none());
}

#[tokio::test]
async fn provisioning_rollback_preserves_user_when_api_key_wallet_exists() {
    let now = chrono::Utc::now();
    let user = StoredUserAuthRecord::new(
        "api-key-wallet-user".to_string(),
        Some("api-key-wallet@example.com".to_string()),
        true,
        "api-key-wallet-user".to_string(),
        Some("$2b$12$4qL4tdcsFwVaDTw5Ck3xzu8GpNdre56DiNR6Dnw7t6gCXaEnqAe7G".to_string()),
        "user".to_string(),
        "local".to_string(),
        None,
        None,
        None,
        true,
        false,
        Some(now),
        None,
    )
    .expect("user should build");
    let api_key_wallet = StoredWalletSnapshot::new(
        "api-key-wallet-row".to_string(),
        None,
        Some("api-key-wallet-id".to_string()),
        0.0,
        0.0,
        "finite".to_string(),
        "USD".to_string(),
        "active".to_string(),
        0.0,
        0.0,
        0.0,
        0.0,
        now.timestamp(),
    )
    .expect("wallet should build");
    let user_repository = Arc::new(InMemoryUserReadRepository::seed_auth_users([user]));
    let wallet_repository = Arc::new(InMemoryWalletRepository::seed([api_key_wallet]));
    let state = GatewayDataState::with_user_and_wallet_for_tests(
        user_repository.clone(),
        wallet_repository.clone(),
    );

    let error = state
        .rollback_provisional_auth_user_with_wallet("api-key-wallet-user", None)
        .await
        .expect_err("an API-key wallet must block user rollback");
    assert!(matches!(error, DataLayerError::UnexpectedValue(_)));
    assert!(user_repository
        .find_user_auth_by_id("api-key-wallet-user")
        .await
        .expect("user lookup should succeed")
        .is_some());
    assert!(wallet_repository
        .find(WalletLookupKey::ApiKeyId("api-key-wallet-id"))
        .await
        .expect("wallet lookup should succeed")
        .is_some());
}

#[tokio::test]
async fn provisioning_rollback_rejects_a_wallet_id_owned_by_another_user() {
    let now = chrono::Utc::now();
    let target_user = StoredUserAuthRecord::new(
        "target-user".to_string(),
        Some("target@example.com".to_string()),
        true,
        "target-user".to_string(),
        Some("$2b$12$4qL4tdcsFwVaDTw5Ck3xzu8GpNdre56DiNR6Dnw7t6gCXaEnqAe7G".to_string()),
        "user".to_string(),
        "local".to_string(),
        None,
        None,
        None,
        true,
        false,
        Some(now),
        None,
    )
    .expect("target user should build");
    let other_user_wallet = StoredWalletSnapshot::new(
        "other-user-wallet".to_string(),
        Some("other-user".to_string()),
        None,
        0.0,
        0.0,
        "finite".to_string(),
        "USD".to_string(),
        "active".to_string(),
        0.0,
        0.0,
        0.0,
        0.0,
        now.timestamp(),
    )
    .expect("wallet should build");
    let user_repository = Arc::new(InMemoryUserReadRepository::seed_auth_users([target_user]));
    let wallet_repository = Arc::new(InMemoryWalletRepository::seed([other_user_wallet]));
    let state = GatewayDataState::with_user_and_wallet_for_tests(
        user_repository.clone(),
        wallet_repository.clone(),
    );

    let error = state
        .rollback_provisional_auth_user_with_wallet("target-user", Some("other-user-wallet"))
        .await
        .expect_err("a live supplied wallet id must block user deletion");
    assert!(matches!(error, DataLayerError::UnexpectedValue(_)));
    assert!(user_repository
        .find_user_auth_by_id("target-user")
        .await
        .expect("user lookup should succeed")
        .is_some());
    assert!(wallet_repository
        .find(WalletLookupKey::WalletId("other-user-wallet"))
        .await
        .expect("wallet lookup should succeed")
        .is_some());
}

fn sample_snapshot_with_role(
    api_key_id: &str,
    user_id: &str,
    role: &str,
) -> StoredAuthApiKeySnapshot {
    StoredAuthApiKeySnapshot::new(
        user_id.to_string(),
        "alice".to_string(),
        Some("alice@example.com".to_string()),
        role.to_string(),
        "local".to_string(),
        true,
        false,
        Some(serde_json::json!(["openai"])),
        Some(serde_json::json!(["openai:chat"])),
        Some(serde_json::json!(["gpt-5"])),
        api_key_id.to_string(),
        Some("default".to_string()),
        true,
        false,
        false,
        Some(60),
        Some(5),
        Some(200),
        Some(serde_json::json!(["openai"])),
        Some(serde_json::json!(["openai:chat"])),
        Some(serde_json::json!(["gpt-5"])),
    )
    .expect("snapshot should build")
}

fn sample_auth_user(user_id: &str, role: &str) -> StoredUserAuthRecord {
    StoredUserAuthRecord::new(
        user_id.to_string(),
        Some("alice@example.com".to_string()),
        true,
        "alice".to_string(),
        Some("hash".to_string()),
        role.to_string(),
        "local".to_string(),
        Some(serde_json::json!(["openai"])),
        Some(serde_json::json!(["openai:chat"])),
        Some(serde_json::json!(["gpt-5"])),
        true,
        false,
        None,
        None,
    )
    .expect("auth user should build")
}

fn sample_group(
    id: &str,
    priority: i32,
    allowed_models: Option<Vec<&str>>,
    allowed_models_mode: &str,
    rate_limit: Option<i32>,
    rate_limit_mode: &str,
) -> StoredUserGroup {
    StoredUserGroup {
        id: id.to_string(),
        name: id.to_string(),
        normalized_name: id.to_string(),
        description: None,
        priority,
        allowed_providers: None,
        allowed_providers_mode: "unrestricted".to_string(),
        allowed_api_formats: None,
        allowed_api_formats_mode: "unrestricted".to_string(),
        allowed_models: allowed_models.map(|values| {
            values
                .into_iter()
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        }),
        allowed_models_mode: allowed_models_mode.to_string(),
        rate_limit,
        rate_limit_mode: rate_limit_mode.to_string(),
        created_at: None,
        updated_at: None,
    }
}

#[test]
fn list_policy_intersects_unrestricted_group_union_with_user_restriction() {
    let groups = vec![
        sample_group("default", 0, None, "unrestricted", None, "system"),
        sample_group(
            "restricted",
            10,
            Some(vec!["gpt-5", "gpt-4.1"]),
            "specific",
            None,
            "system",
        ),
    ];

    let policy = resolve_effective_list_policy(
        Some(vec!["gpt-4.1".to_string(), "gemini-2.5-pro".to_string()]),
        "specific",
        &groups,
        |group| (&group.allowed_models_mode, group.allowed_models.clone()),
    );

    assert_eq!(
        policy,
        Some(vec!["gpt-4.1".to_string(), "gemini-2.5-pro".to_string()])
    );
}

#[test]
fn api_format_policy_intersection_preserves_search_companion_scope() {
    let mut responses_group = sample_group("responses", 10, None, "unrestricted", None, "system");
    responses_group.allowed_api_formats = Some(vec!["openai:responses".to_string()]);
    responses_group.allowed_api_formats_mode = "specific".to_string();

    let search_policy = resolve_effective_api_format_policy(
        Some(vec!["openai:search".to_string()]),
        "specific",
        std::slice::from_ref(&responses_group),
        |group| {
            (
                &group.allowed_api_formats_mode,
                group.allowed_api_formats.clone(),
            )
        },
    );
    assert_eq!(search_policy, Some(vec!["openai:search".to_string()]));

    responses_group.allowed_api_formats = Some(vec!["openai:search".to_string()]);
    let responses_policy = resolve_effective_api_format_policy(
        Some(vec!["openai:responses".to_string()]),
        "specific",
        &[responses_group],
        |group| {
            (
                &group.allowed_api_formats_mode,
                group.allowed_api_formats.clone(),
            )
        },
    );
    assert_eq!(responses_policy, Some(vec!["openai:search".to_string()]));
}

#[test]
fn list_policy_unions_multiple_group_restrictions_legacy_case() {
    let groups = vec![
        sample_group(
            "team-a",
            10,
            Some(vec!["gpt-5", "gpt-4.1"]),
            "specific",
            None,
            "system",
        ),
        sample_group(
            "team-b",
            20,
            Some(vec!["gpt-4.1", "gemini-2.5-pro"]),
            "specific",
            None,
            "system",
        ),
    ];

    let policy = resolve_effective_list_policy(None, "unrestricted", &groups, |group| {
        (&group.allowed_models_mode, group.allowed_models.clone())
    });

    assert_eq!(
        policy,
        Some(vec![
            "gemini-2.5-pro".to_string(),
            "gpt-4.1".to_string(),
            "gpt-5".to_string()
        ])
    );
}

#[test]
fn list_policy_unions_multiple_group_restrictions() {
    let groups = vec![
        sample_group(
            "team-a",
            10,
            Some(vec!["gpt-5", "gpt-4.1"]),
            "specific",
            None,
            "system",
        ),
        sample_group(
            "team-b",
            20,
            Some(vec!["gpt-4.1", "gemini-2.5-pro"]),
            "specific",
            None,
            "system",
        ),
    ];

    let policy = resolve_effective_list_policy(None, "unrestricted", &groups, |group| {
        (&group.allowed_models_mode, group.allowed_models.clone())
    });

    assert_eq!(
        policy,
        Some(vec![
            "gemini-2.5-pro".to_string(),
            "gpt-4.1".to_string(),
            "gpt-5".to_string()
        ])
    );
}

#[test]
fn unrestricted_group_makes_group_policy_unrestricted() {
    let groups = vec![
        sample_group(
            "restricted",
            10,
            Some(vec!["gpt-5"]),
            "specific",
            None,
            "system",
        ),
        sample_group("unrestricted", 20, None, "unrestricted", None, "system"),
    ];

    let policy = resolve_effective_list_policy(None, "unrestricted", &groups, |group| {
        (&group.allowed_models_mode, group.allowed_models.clone())
    });

    assert_eq!(policy, None);
}

#[test]
fn deny_all_group_does_not_remove_other_group_grants() {
    let groups = vec![
        sample_group("deny", 10, None, "deny_all", None, "system"),
        sample_group(
            "restricted",
            20,
            Some(vec!["gpt-5"]),
            "specific",
            None,
            "system",
        ),
    ];

    let policy = resolve_effective_list_policy(None, "unrestricted", &groups, |group| {
        (&group.allowed_models_mode, group.allowed_models.clone())
    });

    assert_eq!(policy, Some(vec!["gpt-5".to_string()]));
}

#[test]
fn user_unrestricted_does_not_bypass_group_restrictions() {
    let groups = vec![sample_group(
        "restricted",
        10,
        Some(vec!["gpt-5"]),
        "specific",
        None,
        "system",
    )];

    let policy = resolve_effective_list_policy(None, "unrestricted", &groups, |group| {
        (&group.allowed_models_mode, group.allowed_models.clone())
    });

    assert_eq!(policy, Some(vec!["gpt-5".to_string()]));
}

#[test]
fn rate_limit_policy_uses_highest_group_limit_before_user_restriction() {
    let groups = vec![
        sample_group("default", 10, None, "unrestricted", Some(30), "custom"),
        sample_group("tier-1", 20, None, "unrestricted", Some(100), "custom"),
    ];

    assert_eq!(
        resolve_effective_rate_limit_policy(Some(120), "custom", &groups),
        Some(100)
    );
}

#[test]
fn rate_limit_unlimited_group_overrides_limited_groups() {
    let groups = vec![
        sample_group("default", 10, None, "unrestricted", Some(30), "custom"),
        sample_group("tier-2", 20, None, "unrestricted", Some(0), "custom"),
    ];

    assert_eq!(
        resolve_effective_rate_limit_policy(None, "system", &groups),
        Some(0)
    );
}

#[test]
fn rate_limit_user_policy_still_restricts_group_grants() {
    let groups = vec![sample_group(
        "tier-1",
        10,
        None,
        "unrestricted",
        Some(100),
        "custom",
    )];

    assert_eq!(
        resolve_effective_rate_limit_policy(Some(60), "custom", &groups),
        Some(60)
    );
}

#[tokio::test]
async fn admin_non_standalone_snapshot_applies_group_and_key_policies() {
    let mut snapshot =
        sample_snapshot_with_role("key-admin", "admin-1", "admin").with_user_rate_limit(Some(120));
    snapshot.api_key_allowed_providers = Some(vec!["anthropic".to_string()]);
    snapshot.api_key_allowed_api_formats = Some(vec!["anthropic:messages".to_string()]);
    snapshot.api_key_allowed_models = Some(vec!["claude-sonnet-4-5".to_string()]);
    snapshot.api_key_rate_limit = Some(5);
    snapshot.api_key_concurrent_limit = Some(1);

    let auth_repository = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed(vec![(
        Some("hash-admin".to_string()),
        snapshot,
    )]));
    let user_repository = Arc::new(InMemoryUserReadRepository::seed_auth_users(vec![
        sample_auth_user("admin-1", "admin"),
    ]));
    let group = user_repository
        .create_user_group(UpsertUserGroupRecord {
            name: "Restricted".to_string(),
            description: None,
            priority: 10,
            allowed_providers: Some(vec!["openai".to_string()]),
            allowed_providers_mode: "specific".to_string(),
            allowed_api_formats: Some(vec!["openai:chat".to_string()]),
            allowed_api_formats_mode: "specific".to_string(),
            allowed_models: Some(vec!["gpt-4.1".to_string()]),
            allowed_models_mode: "specific".to_string(),
            rate_limit: Some(1),
            rate_limit_mode: "custom".to_string(),
        })
        .await
        .expect("group should create")
        .expect("group should exist");
    user_repository
        .add_user_to_group(&group.id, "admin-1")
        .await
        .expect("group membership should create");

    let state = GatewayDataState::with_auth_api_key_reader_for_tests(auth_repository)
        .with_user_reader(user_repository);
    let resolved = state
        .read_auth_api_key_snapshot_by_key_hash("hash-admin", 100)
        .await
        .expect("snapshot should resolve")
        .expect("snapshot should exist");

    assert_eq!(resolved.user_role, "admin");
    assert_eq!(resolved.effective_allowed_providers(), Some(&[][..]));
    assert_eq!(resolved.effective_allowed_api_formats(), Some(&[][..]));
    assert_eq!(resolved.effective_allowed_models(), Some(&[][..]));
    assert_eq!(resolved.user_rate_limit, Some(1));
    assert_eq!(resolved.api_key_rate_limit, Some(5));
    assert_eq!(resolved.api_key_concurrent_limit, Some(1));
}

#[tokio::test]
async fn current_admin_role_refreshes_without_bypassing_key_policies() {
    let mut snapshot = sample_snapshot("key-admin", "admin-1");
    snapshot.api_key_allowed_providers = Some(vec!["anthropic".to_string()]);
    snapshot.api_key_allowed_api_formats = Some(vec!["anthropic:messages".to_string()]);
    snapshot.api_key_allowed_models = Some(vec!["claude-sonnet-4-5".to_string()]);

    let auth_repository = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed(vec![(
        Some("hash-admin".to_string()),
        snapshot,
    )]));
    let user_repository = Arc::new(InMemoryUserReadRepository::seed_auth_users(vec![
        sample_auth_user("admin-1", "admin"),
    ]));
    let state = GatewayDataState::with_auth_api_key_reader_for_tests(auth_repository)
        .with_user_reader(user_repository);

    let resolved = state
        .read_auth_api_key_snapshot_by_key_hash("hash-admin", 100)
        .await
        .expect("snapshot should resolve")
        .expect("snapshot should exist");

    assert_eq!(resolved.user_role, "admin");
    assert_eq!(
        resolved.effective_allowed_providers(),
        Some(&["anthropic".to_string()][..])
    );
    assert_eq!(
        resolved.effective_allowed_api_formats(),
        Some(&["anthropic:messages".to_string()][..])
    );
    assert_eq!(
        resolved.effective_allowed_models(),
        Some(&["claude-sonnet-4-5".to_string()][..])
    );
    assert_eq!(resolved.user_rate_limit, None);
    assert_eq!(resolved.api_key_rate_limit, Some(60));
    assert_eq!(resolved.api_key_concurrent_limit, Some(5));
}

#[tokio::test]
async fn current_user_role_replaces_stored_admin_role() {
    let snapshot = sample_snapshot_with_role("key-user", "user-1", "admin");
    let auth_repository = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed(vec![(
        Some("hash-user".to_string()),
        snapshot,
    )]));
    let user_repository = Arc::new(InMemoryUserReadRepository::seed_auth_users(vec![
        sample_auth_user("user-1", "user"),
    ]));
    let state = GatewayDataState::with_auth_api_key_reader_for_tests(auth_repository)
        .with_user_reader(user_repository);

    let resolved = state
        .read_auth_api_key_snapshot_by_key_hash("hash-user", 100)
        .await
        .expect("snapshot should resolve")
        .expect("snapshot should exist");

    assert_eq!(resolved.user_role, "user");
}

#[tokio::test]
async fn user_personal_policy_fields_are_ignored_when_groups_are_applied() {
    let mut snapshot = sample_snapshot("key-user", "user-1").with_user_rate_limit(Some(200));
    snapshot.api_key_allowed_providers = None;
    snapshot.api_key_allowed_api_formats = None;
    snapshot.api_key_allowed_models = None;

    let auth_repository = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed(vec![(
        Some("hash-user".to_string()),
        snapshot,
    )]));
    let user = sample_auth_user("user-1", "user");
    let user_repository = Arc::new(InMemoryUserReadRepository::seed_auth_users(vec![
        user.clone()
    ]));
    let group = user_repository
        .create_user_group(UpsertUserGroupRecord {
            name: "Group Policy".to_string(),
            description: None,
            priority: 10,
            allowed_providers: Some(vec!["anthropic".to_string()]),
            allowed_providers_mode: "specific".to_string(),
            allowed_api_formats: Some(vec!["claude:messages".to_string()]),
            allowed_api_formats_mode: "specific".to_string(),
            allowed_models: Some(vec!["claude-sonnet-4-5".to_string()]),
            allowed_models_mode: "specific".to_string(),
            rate_limit: Some(30),
            rate_limit_mode: "custom".to_string(),
        })
        .await
        .expect("group should create")
        .expect("group should exist");
    user_repository
        .add_user_to_group(&group.id, "user-1")
        .await
        .expect("group membership should create");

    let state = GatewayDataState::with_auth_api_key_reader_for_tests(auth_repository)
        .with_user_reader(user_repository);
    let resolved = state
        .read_auth_api_key_snapshot_by_key_hash("hash-user", 100)
        .await
        .expect("snapshot should resolve")
        .expect("snapshot should exist");

    assert_eq!(
        resolved.effective_allowed_providers(),
        Some(&["anthropic".to_string()][..])
    );
    assert_eq!(
        resolved.effective_allowed_api_formats(),
        Some(&["claude:messages".to_string()][..])
    );
    assert_eq!(
        resolved.effective_allowed_models(),
        Some(&["claude-sonnet-4-5".to_string()][..])
    );
    assert_eq!(resolved.user_rate_limit, Some(30));

    let catalog_policies = state
        .resolve_user_effective_list_policies(&user)
        .await
        .expect("catalog policies should resolve");
    assert_eq!(
        catalog_policies.allowed_providers.as_deref(),
        resolved.effective_allowed_providers()
    );
    assert_eq!(
        catalog_policies.allowed_api_formats.as_deref(),
        resolved.effective_allowed_api_formats()
    );
    assert_eq!(
        catalog_policies.allowed_models.as_deref(),
        resolved.effective_allowed_models()
    );
}

#[tokio::test]
async fn group_responses_permission_and_key_search_scope_resolve_to_search() {
    let mut snapshot = sample_snapshot("key-search", "user-search");
    snapshot.api_key_allowed_api_formats = Some(vec!["openai:search".to_string()]);
    let auth_repository = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed(vec![(
        Some("hash-search".to_string()),
        snapshot,
    )]));
    let user_repository = Arc::new(InMemoryUserReadRepository::seed_auth_users(vec![
        sample_auth_user("user-search", "user"),
    ]));
    let group = user_repository
        .create_user_group(UpsertUserGroupRecord {
            name: "Responses".to_string(),
            description: None,
            priority: 10,
            allowed_providers: None,
            allowed_providers_mode: "unrestricted".to_string(),
            allowed_api_formats: Some(vec!["openai:responses".to_string()]),
            allowed_api_formats_mode: "specific".to_string(),
            allowed_models: None,
            allowed_models_mode: "unrestricted".to_string(),
            rate_limit: None,
            rate_limit_mode: "system".to_string(),
        })
        .await
        .expect("group should create")
        .expect("group should exist");
    user_repository
        .add_user_to_group(&group.id, "user-search")
        .await
        .expect("group membership should create");

    let state = GatewayDataState::with_auth_api_key_reader_for_tests(auth_repository)
        .with_user_reader(user_repository);
    let resolved = state
        .read_auth_api_key_snapshot_by_key_hash("hash-search", 100)
        .await
        .expect("snapshot should resolve")
        .expect("snapshot should exist");

    assert_eq!(
        resolved.effective_allowed_api_formats(),
        Some(&["openai:search".to_string()][..])
    );
}

#[tokio::test]
async fn snapshot_without_user_reader_uses_stored_policy_intersection() {
    let mut snapshot = sample_snapshot("key-search", "user-search");
    snapshot.api_key_allowed_api_formats = Some(vec!["openai:search".to_string()]);
    let auth_repository = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed(vec![(
        Some("hash-search".to_string()),
        snapshot,
    )]));
    let state = GatewayDataState::with_auth_api_key_reader_for_tests(auth_repository);

    let resolved = state
        .read_auth_api_key_snapshot_by_key_hash("hash-search", 100)
        .await
        .expect("snapshot should resolve")
        .expect("snapshot should exist");

    assert_eq!(resolved.effective_allowed_api_formats(), Some(&[][..]));
}

#[tokio::test]
async fn missing_current_user_uses_stored_policy_intersection() {
    let mut snapshot = sample_snapshot("key-search", "missing-user");
    snapshot.api_key_allowed_api_formats = Some(vec!["openai:search".to_string()]);
    let auth_repository = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed(vec![(
        Some("hash-search".to_string()),
        snapshot,
    )]));
    let user_repository = Arc::new(InMemoryUserReadRepository::default());
    let state = GatewayDataState::with_auth_api_key_reader_for_tests(auth_repository)
        .with_user_reader(user_repository);

    let resolved = state
        .read_auth_api_key_snapshot_by_key_hash("hash-search", 100)
        .await
        .expect("snapshot should resolve")
        .expect("snapshot should exist");

    assert_eq!(resolved.effective_allowed_api_formats(), Some(&[][..]));
}

#[tokio::test]
async fn data_state_lists_auth_api_key_export_records() {
    let repository = Arc::new(
        InMemoryAuthApiKeySnapshotRepository::seed(vec![
            (
                Some("hash-user".to_string()),
                sample_snapshot("key-user", "user-1"),
            ),
            (
                Some("hash-standalone".to_string()),
                sample_snapshot("key-standalone", "admin-1"),
            ),
        ])
        .with_export_records(vec![
            StoredAuthApiKeyExportRecord::new(
                "user-1".to_string(),
                "key-user".to_string(),
                "hash-user".to_string(),
                Some("enc-user".to_string()),
                Some("default".to_string()),
                None,
                None,
                Some(serde_json::json!(["gpt-5"])),
                Some(60),
                Some(5),
                Some(serde_json::json!({"cache_1h": true})),
                true,
                Some(200),
                false,
                9,
                0,
                1.75,
                false,
            )
            .expect("user export record should build"),
            StoredAuthApiKeyExportRecord::new(
                "admin-1".to_string(),
                "key-standalone".to_string(),
                "hash-standalone".to_string(),
                Some("enc-standalone".to_string()),
                Some("standalone".to_string()),
                None,
                None,
                None,
                None,
                Some(1),
                None,
                true,
                None,
                true,
                2,
                0,
                0.5,
                true,
            )
            .expect("standalone export record should build"),
        ]),
    );

    let state = GatewayDataState::with_auth_api_key_reader_for_tests(repository);

    let user_records = state
        .list_auth_api_key_export_records_by_user_ids(&["user-1".to_string()])
        .await
        .expect("user export records should load");
    assert_eq!(user_records.len(), 1);
    assert_eq!(user_records[0].api_key_id, "key-user");
    assert_eq!(user_records[0].total_requests, 9);

    let selected_records = state
        .list_auth_api_key_export_records_by_ids(&[
            "key-standalone".to_string(),
            "missing".to_string(),
            "key-user".to_string(),
        ])
        .await
        .expect("selected export records should load");
    assert_eq!(selected_records.len(), 2);
    assert_eq!(selected_records[0].api_key_id, "key-standalone");
    assert_eq!(selected_records[1].api_key_id, "key-user");

    let paged_records = state
        .list_auth_api_key_export_standalone_records_page(
            &aether_data_runtime::repository::auth::StandaloneApiKeyExportListQuery {
                skip: 0,
                limit: 10,
                is_active: Some(true),
            },
        )
        .await
        .expect("paged standalone export records should load");
    assert_eq!(paged_records.len(), 1);
    assert_eq!(paged_records[0].api_key_id, "key-standalone");
    assert_eq!(
        state
            .count_auth_api_key_export_standalone_records(Some(true))
            .await
            .expect("standalone export count should load"),
        1
    );

    let standalone_records = state
        .list_auth_api_key_export_standalone_records()
        .await
        .expect("standalone export records should load");
    assert_eq!(standalone_records.len(), 1);
    assert_eq!(standalone_records[0].api_key_id, "key-standalone");
    assert!(standalone_records[0].is_standalone);
}
