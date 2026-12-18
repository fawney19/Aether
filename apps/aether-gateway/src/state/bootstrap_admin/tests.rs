use super::BootstrapAdminConfig;
use crate::AppState;
use aether_data_runtime::repository::wallet::WalletLookupKey;

fn bootstrap_config() -> BootstrapAdminConfig {
    BootstrapAdminConfig {
        email: Some("admin@example.com".to_string()),
        username: "admin".to_string(),
        password: "Secret123!".to_string(),
    }
}

fn sample_local_admin(
    user_id: &str,
    username: &str,
    email: Option<&str>,
) -> aether_data_runtime::repository::users::StoredUserAuthRecord {
    aether_data_runtime::repository::users::StoredUserAuthRecord::new(
        user_id.to_string(),
        email.map(|value| value.to_string()),
        true,
        username.to_string(),
        Some(
            bcrypt::hash("Secret123!", bcrypt::DEFAULT_COST)
                .expect("sample admin password hash should build"),
        ),
        "admin".to_string(),
        "local".to_string(),
        None,
        None,
        None,
        true,
        false,
        Some(chrono::Utc::now()),
        None,
    )
    .expect("sample admin should build")
}

#[tokio::test]
async fn bootstrap_admin_creates_missing_admin_and_wallet() {
    let state = AppState::new().expect("state should build");

    state
        .bootstrap_admin_from_config(bootstrap_config())
        .await
        .expect("bootstrap should succeed");

    let user = state
        .find_user_auth_by_identifier("admin")
        .await
        .expect("lookup should succeed")
        .expect("admin should exist");
    assert_eq!(user.role, "admin");
    assert_eq!(user.auth_source, "local");
    assert_eq!(user.email.as_deref(), Some("admin@example.com"));
    assert!(bcrypt::verify(
        "Secret123!",
        user.password_hash
            .as_deref()
            .expect("password hash should exist")
    )
    .expect("password hash should verify"));

    let wallet = state
        .find_wallet(WalletLookupKey::UserId(&user.id))
        .await
        .expect("wallet lookup should succeed")
        .expect("wallet should exist");
    assert_eq!(wallet.limit_mode, "unlimited");
}

#[tokio::test]
async fn bootstrap_admin_repairs_missing_wallet_for_existing_matching_admin() {
    let existing = sample_local_admin("admin-user-1", "admin", Some("admin@example.com"));
    let state = AppState::new()
        .expect("state should build")
        .with_auth_users_for_tests([existing.clone()]);

    state
        .bootstrap_admin_from_config(bootstrap_config())
        .await
        .expect("bootstrap should succeed");

    let wallet = state
        .find_wallet(WalletLookupKey::UserId(&existing.id))
        .await
        .expect("wallet lookup should succeed")
        .expect("wallet should exist");
    assert_eq!(wallet.limit_mode, "unlimited");
}

#[tokio::test]
async fn bootstrap_admin_rejects_existing_non_admin_collision() {
    let existing = aether_data_runtime::repository::users::StoredUserAuthRecord::new(
        "user-1".to_string(),
        Some("admin@example.com".to_string()),
        true,
        "admin".to_string(),
        Some(
            bcrypt::hash("Secret123!", bcrypt::DEFAULT_COST)
                .expect("sample password hash should build"),
        ),
        "user".to_string(),
        "local".to_string(),
        None,
        None,
        None,
        true,
        false,
        Some(chrono::Utc::now()),
        None,
    )
    .expect("sample user should build");
    let state = AppState::new()
        .expect("state should build")
        .with_auth_users_for_tests([existing]);

    let err = state
        .bootstrap_admin_from_config(bootstrap_config())
        .await
        .expect_err("bootstrap should fail");
    let detail = format!("{err:?}");
    assert!(detail.contains("not an active local admin"));
}

#[test]
fn bootstrap_admin_config_reads_admin_env_names() {
    let vars = std::collections::BTreeMap::from([
        ("ADMIN_EMAIL".to_string(), "admin@example.com".to_string()),
        ("ADMIN_USERNAME".to_string(), "admin".to_string()),
        ("ADMIN_PASSWORD".to_string(), "Secret123!".to_string()),
    ]);

    let config = BootstrapAdminConfig::from_lookup(|key| vars.get(key).cloned())
        .expect("config parsing should succeed")
        .expect("config should exist");
    assert_eq!(
        config,
        BootstrapAdminConfig {
            email: Some("admin@example.com".to_string()),
            username: "admin".to_string(),
            password: "Secret123!".to_string(),
        }
    );
}

#[test]
fn bootstrap_admin_config_debug_output_redacts_password() {
    let config = bootstrap_config();
    let debug = format!("{config:?}");
    assert!(debug.contains("[REDACTED]"));
    assert!(!debug.contains("Secret123!"));
}

#[test]
fn bootstrap_admin_config_rejects_partial_env() {
    let vars =
        std::collections::BTreeMap::from([("ADMIN_USERNAME".to_string(), "admin".to_string())]);

    let err = BootstrapAdminConfig::from_lookup(|key| vars.get(key).cloned())
        .expect_err("partial config should fail");
    let detail = format!("{err:?}");
    assert!(detail.contains("bootstrap admin env is partially configured"));
}
