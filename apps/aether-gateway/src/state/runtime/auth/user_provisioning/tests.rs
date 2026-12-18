use super::*;
use aether_data_runtime::repository::users::StoredUserAuthRecord;
use aether_data_runtime::repository::wallet::{StoredWalletSnapshot, WalletLookupKey};

#[test]
fn ldap_identity_email_uses_the_canonical_account_namespace() {
    assert_eq!(
        normalize_ldap_identity_email("  Alice@Example.COM  ").as_deref(),
        Some("alice@example.com")
    );
    assert_eq!(normalize_ldap_identity_email("   "), None);
}

fn provisional_user(user_id: &str) -> StoredUserAuthRecord {
    let now = chrono::Utc::now();
    StoredUserAuthRecord::new(
        user_id.to_string(),
        Some(format!("{user_id}@example.com")),
        true,
        user_id.to_string(),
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
    .expect("user should build")
}

#[tokio::test]
async fn ldap_provisioning_preserves_only_new_wallet_id() {
    let state = AppState::new()
        .expect("state should build")
        .with_auth_users_for_tests(Vec::<StoredUserAuthRecord>::new())
        .with_auth_wallets_for_tests(Vec::<StoredWalletSnapshot>::new());
    let logged_in_at = chrono::Utc::now();

    let first = state
        .get_or_create_ldap_auth_user_with_wallet_outcome(
            "  Alice@Example.COM ".to_string(),
            "alice".to_string(),
            Some("uid=alice,dc=example".to_string()),
            Some("alice".to_string()),
            logged_in_at,
            10.0,
            false,
        )
        .await
        .expect("LDAP provisioning should succeed")
        .expect("new LDAP user should be returned");
    let first_wallet_id = first
        .owned_wallet_id
        .clone()
        .expect("new provisioning should report its wallet id");
    assert_eq!(first.user.email.as_deref(), Some("alice@example.com"));
    assert!(state
        .find_wallet(WalletLookupKey::WalletId(&first_wallet_id))
        .await
        .expect("wallet lookup should succeed")
        .is_some());

    let replay = state
        .get_or_create_ldap_auth_user_with_wallet_outcome(
            "ALICE@example.com".to_string(),
            "alice".to_string(),
            None,
            Some("alice".to_string()),
            logged_in_at,
            99.0,
            false,
        )
        .await
        .expect("LDAP replay should succeed")
        .expect("existing LDAP user should be returned");
    assert_eq!(replay.user.id, first.user.id);
    assert_eq!(replay.owned_wallet_id, None);
    assert_eq!(
        state
            .find_wallet(WalletLookupKey::WalletId(&first_wallet_id))
            .await
            .expect("wallet lookup should succeed")
            .expect("existing wallet should remain")
            .gift_balance,
        10.0
    );
}

#[tokio::test]
async fn test_store_rollback_preserves_user_with_active_wallet() {
    let user_id = "active-provisional-user";
    let wallet = StoredWalletSnapshot::new(
        "active-provisional-wallet".to_string(),
        Some(user_id.to_string()),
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
        chrono::Utc::now().timestamp(),
    )
    .expect("wallet should build");
    let wallet_id = wallet.id.clone();
    let state = AppState::new()
        .expect("state should build")
        .with_auth_users_for_tests([provisional_user(user_id)])
        .with_auth_wallets_for_tests([wallet]);

    assert!(state
        .rollback_provisional_auth_user_with_wallet(user_id, Some(wallet_id.as_str()))
        .await
        .is_err());
    assert!(state
        .find_user_auth_by_id(user_id)
        .await
        .expect("user lookup should succeed")
        .is_some());
    assert!(state
        .find_wallet(WalletLookupKey::UserId(user_id))
        .await
        .expect("wallet lookup should succeed")
        .is_some());
}

#[tokio::test]
async fn test_store_rollback_rejects_wallet_id_owned_by_another_user() {
    let target_user_id = "target-provisional-user";
    let other_user_id = "other-user";
    let other_wallet = StoredWalletSnapshot::new(
        "other-user-wallet".to_string(),
        Some(other_user_id.to_string()),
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
        chrono::Utc::now().timestamp(),
    )
    .expect("wallet should build");
    let state = AppState::new()
        .expect("state should build")
        .with_auth_users_for_tests([provisional_user(target_user_id)])
        .with_auth_wallets_for_tests([other_wallet]);

    assert!(state
        .rollback_provisional_auth_user_with_wallet(target_user_id, Some("other-user-wallet"),)
        .await
        .is_err());
    assert!(state
        .find_user_auth_by_id(target_user_id)
        .await
        .expect("user lookup should succeed")
        .is_some());
    assert!(state
        .find_wallet(WalletLookupKey::WalletId("other-user-wallet"))
        .await
        .expect("wallet lookup should succeed")
        .is_some());
}

#[tokio::test]
async fn test_store_rollback_removes_user_when_wallet_is_absent() {
    let user_id = "no-wallet-provisional-user";
    let state = AppState::new()
        .expect("state should build")
        .with_auth_users_for_tests([provisional_user(user_id)]);

    state
        .rollback_provisional_auth_user_with_wallet(user_id, Some("missing-wallet"))
        .await
        .expect("confirmed wallet absence should allow rollback");
    assert!(state
        .find_user_auth_by_id(user_id)
        .await
        .expect("user lookup should succeed")
        .is_none());
}

#[tokio::test]
async fn test_store_rollback_preserves_user_when_api_key_wallet_exists() {
    let user_id = "api-key-wallet-provisional-user";
    let api_key_wallet = StoredWalletSnapshot::new(
        "api-key-wallet-provisional".to_string(),
        None,
        Some("api-key-owned-by-user".to_string()),
        0.0,
        0.0,
        "finite".to_string(),
        "USD".to_string(),
        "active".to_string(),
        0.0,
        0.0,
        0.0,
        0.0,
        chrono::Utc::now().timestamp(),
    )
    .expect("api-key wallet should build");
    let state = AppState::new()
        .expect("state should build")
        .with_auth_users_for_tests([provisional_user(user_id)])
        .with_auth_wallets_for_tests([api_key_wallet.clone()]);

    assert!(state
        .rollback_provisional_auth_user_with_wallet(user_id, None)
        .await
        .is_err());
    assert!(state
        .find_user_auth_by_id(user_id)
        .await
        .expect("user lookup should succeed")
        .is_some());
    assert!(state
        .find_wallet(WalletLookupKey::ApiKeyId("api-key-owned-by-user"))
        .await
        .expect("wallet lookup should succeed")
        .is_some());
}

#[tokio::test]
async fn test_store_wallet_initialization_records_initial_gift_once_and_rolls_back() {
    let user_id = "gift-provisional-user";
    let state = AppState::new()
        .expect("state should build")
        .with_auth_users_for_tests([provisional_user(user_id)]);

    let first = state
        .initialize_auth_user_wallet_with_outcome(user_id, 7.5, false)
        .await
        .expect("wallet initialization should resolve")
        .expect("wallet should be available");
    assert!(first.created);

    let transaction_store = state
        .admin_wallet_transaction_store
        .as_ref()
        .expect("transaction store should be available")
        .clone();
    {
        let transactions = transaction_store
            .lock()
            .expect("transaction store should lock");
        assert_eq!(transactions.len(), 1);
        let transaction = transactions
            .values()
            .next()
            .expect("initial gift transaction should exist");
        assert_eq!(transaction.wallet_id, first.wallet.id);
        assert_eq!(transaction.category, "gift");
        assert_eq!(transaction.reason_code, "gift_initial");
        assert_eq!(transaction.amount, 7.5);
        assert_eq!(transaction.balance_before, 0.0);
        assert_eq!(transaction.balance_after, 7.5);
        assert_eq!(transaction.gift_balance_before, 0.0);
        assert_eq!(transaction.gift_balance_after, 7.5);
        assert_eq!(transaction.link_type.as_deref(), Some("system_task"));
        assert_eq!(transaction.link_id.as_deref(), Some(user_id));
        assert!(transaction.operator_id.is_none());
    }

    let replay = state
        .initialize_auth_user_wallet_with_outcome(user_id, 99.0, false)
        .await
        .expect("wallet replay should resolve")
        .expect("existing wallet should be returned");
    assert!(!replay.created);
    assert_eq!(replay.wallet.id, first.wallet.id);
    assert_eq!(
        transaction_store
            .lock()
            .expect("transaction store should lock")
            .len(),
        1
    );

    state
        .rollback_provisional_auth_user_with_wallet(user_id, Some(first.wallet.id.as_str()))
        .await
        .expect("rollback should remove the untouched wallet");
    assert!(state
        .find_wallet(WalletLookupKey::UserId(user_id))
        .await
        .expect("wallet lookup should resolve")
        .is_none());
    assert!(state
        .find_user_auth_by_id(user_id)
        .await
        .expect("user lookup should resolve")
        .is_none());
    assert!(transaction_store
        .lock()
        .expect("transaction store should lock")
        .is_empty());
}
