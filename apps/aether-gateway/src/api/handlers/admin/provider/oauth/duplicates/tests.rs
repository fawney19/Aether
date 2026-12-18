use super::{
    acquire_claude_oauth_account_lock, acquire_codex_oauth_account_locks,
    claude_oauth_account_lock_key, codex_agent_identity_account_lock_keys,
    match_claude_provider_oauth_identity, match_codex_provider_oauth_identity,
    match_windsurf_provider_oauth_identity, release_codex_oauth_account_locks,
    release_provider_oauth_account_locks, ClaudeOAuthAccountLockError, CodexOAuthAccountLockError,
};
use crate::api::handlers::admin::request::AdminAppState;
use crate::AppState;
use serde_json::{json, Map, Value};

fn auth_config(value: Value) -> Map<String, Value> {
    value.as_object().cloned().expect("auth config object")
}

#[test]
fn windsurf_identity_matches_account_id_without_email() {
    let new_auth_config = auth_config(json!({
        "provider_type": "windsurf",
        "auth_method": "api_key",
        "account_id": "acct-ws-1"
    }));
    let existing_auth_config = auth_config(json!({
        "provider_type": "windsurf",
        "auth_method": "browser",
        "account_id": "acct-ws-1"
    }));

    assert_eq!(
        match_windsurf_provider_oauth_identity(&new_auth_config, &existing_auth_config),
        Some(true)
    );
}

#[test]
fn claude_identity_prefers_account_uuid_without_using_organization_uuid() {
    let new_auth_config = auth_config(json!({
        "provider_type": "claude_code",
        "account_uuid": "account-1",
        "org_uuid": "shared-org"
    }));
    let same_account = auth_config(json!({
        "provider_type": "claude_code",
        "accountUuid": "account-1",
        "org_uuid": "other-org"
    }));
    let different_account = auth_config(json!({
        "provider_type": "claude_code",
        "account_uuid": "account-2",
        "email": "same@example.com",
        "org_uuid": "shared-org"
    }));
    let organization_only = auth_config(json!({
        "provider_type": "claude_code",
        "org_uuid": "shared-org"
    }));

    assert_eq!(
        match_claude_provider_oauth_identity(&new_auth_config, &same_account),
        Some(true)
    );
    assert_eq!(
        match_claude_provider_oauth_identity(&new_auth_config, &different_account),
        Some(false)
    );
    assert_eq!(
        match_claude_provider_oauth_identity(&new_auth_config, &organization_only),
        None
    );
}

#[test]
fn claude_account_lock_prefers_uuid_and_falls_back_to_normalized_email() {
    let with_uuid = auth_config(json!({
        "account_uuid": "account-1",
        "email": "first@example.com"
    }));
    let same_uuid_other_email = auth_config(json!({
        "accountUuid": "account-1",
        "email": "other@example.com"
    }));
    let email_only_uppercase = auth_config(json!({"email": "User@Example.COM"}));
    let email_only_lowercase = auth_config(json!({"email": "user@example.com"}));

    let uuid_key = claude_oauth_account_lock_key("provider-claude", &with_uuid)
        .expect("uuid lock key should build");
    assert_eq!(
        Some(uuid_key.as_str()),
        claude_oauth_account_lock_key("provider-claude", &same_uuid_other_email).as_deref()
    );
    assert_eq!(
        claude_oauth_account_lock_key("provider-claude", &email_only_uppercase),
        claude_oauth_account_lock_key("provider-claude", &email_only_lowercase)
    );
    assert!(uuid_key.starts_with("provider_oauth_claude_account:"));
    assert!(!uuid_key.contains("account-1"));
    assert!(claude_oauth_account_lock_key("provider-claude", &Map::new()).is_none());
}

#[tokio::test]
async fn concurrent_claude_writes_contend_on_the_same_account_lock() {
    let app = AppState::new().expect("app state should build");
    let state = AdminAppState::new(&app);
    let config = auth_config(json!({
        "provider_type": "claude_code",
        "account_uuid": "account-shared",
        "email": "claude@example.com"
    }));

    let first = acquire_claude_oauth_account_lock(&state, "provider-claude", &config, "first-test")
        .await
        .expect("first Claude lock should acquire");
    let second =
        acquire_claude_oauth_account_lock(&state, "provider-claude", &config, "second-test")
            .await
            .expect_err("second Claude lock should contend");
    assert_eq!(second, ClaudeOAuthAccountLockError::Contended);

    release_provider_oauth_account_locks(&state, first).await;
    let retry = acquire_claude_oauth_account_lock(&state, "provider-claude", &config, "retry-test")
        .await
        .expect("Claude lock should be reusable after release");
    release_provider_oauth_account_locks(&state, retry).await;
}

#[test]
fn codex_agent_identity_matches_runtime_without_account_metadata() {
    let new_auth_config = auth_config(json!({
        "provider_type": "codex",
        "auth_mode": "agentIdentity",
        "agent_runtime_id": "runtime-1",
        "agent_private_key": "new-private-key"
    }));
    let existing_auth_config = auth_config(json!({
        "provider_type": "codex",
        "auth_mode": "agentIdentity",
        "agentRuntimeId": "runtime-1",
        "agent_private_key": "existing-private-key"
    }));

    assert_eq!(
        match_codex_provider_oauth_identity(&new_auth_config, &existing_auth_config),
        Some(true)
    );
}

#[test]
fn direct_and_json_agent_identity_imports_share_account_lock_keys() {
    let direct_identity_hints = auth_config(json!({
        "provider_type": "codex",
        "account_id": "account-1",
        "account_user_id": "account-user-1",
        "user_id": "user-1",
        "email": "agent@example.com"
    }));
    let imported_auth_config = auth_config(json!({
        "provider_type": "codex",
        "auth_mode": "agentIdentity",
        "agent_runtime_id": "runtime-1",
        "accountId": "account-1",
        "chatgptAccountUserId": "account-user-1",
        "chatgptUserId": "user-1",
        "email": "agent@example.com"
    }));

    let direct_keys =
        codex_agent_identity_account_lock_keys("provider-codex", &direct_identity_hints);
    let imported_keys =
        codex_agent_identity_account_lock_keys("provider-codex", &imported_auth_config);
    let shared_keys = direct_keys
        .iter()
        .filter(|key| imported_keys.contains(key))
        .collect::<Vec<_>>();

    assert_eq!(shared_keys.len(), 5);
}

#[tokio::test]
async fn ordinary_codex_oauth_and_agent_identity_share_runtime_account_locks() {
    let app = AppState::new().expect("app state should build");
    let state = AdminAppState::new(&app);
    let ordinary = auth_config(json!({
        "provider_type": "codex",
        "account_id": "account-1",
        "account_user_id": "account-user-1",
        "user_id": "user-1",
        "email": "agent@example.com"
    }));
    let agent = auth_config(json!({
        "provider_type": "codex",
        "auth_mode": "agentIdentity",
        "agent_runtime_id": "runtime-1",
        "account_id": "account-1",
        "account_user_id": "account-user-1",
        "user_id": "user-1",
        "email": "agent@example.com"
    }));

    let first =
        acquire_codex_oauth_account_locks(&state, "provider-codex", &ordinary, "ordinary-test")
            .await
            .expect("ordinary OAuth lock should acquire");
    let second = acquire_codex_oauth_account_locks(&state, "provider-codex", &agent, "agent-test")
        .await
        .expect_err("Agent Identity must contend on the same account locks");
    assert_eq!(second, CodexOAuthAccountLockError::Contended);

    release_codex_oauth_account_locks(&state, first).await;
    let third =
        acquire_codex_oauth_account_locks(&state, "provider-codex", &agent, "agent-retry-test")
            .await
            .expect("account locks should be reusable after release");
    release_codex_oauth_account_locks(&state, third).await;
}

#[tokio::test]
async fn codex_oauth_account_lock_rejects_identity_free_config() {
    let app = AppState::new().expect("app state should build");
    let state = AdminAppState::new(&app);
    let config = auth_config(json!({"provider_type": "codex"}));

    let error = acquire_codex_oauth_account_locks(
        &state,
        "provider-codex",
        &config,
        "missing-identity-test",
    )
    .await
    .expect_err("identity-free Codex writes must not proceed unlocked");

    assert_eq!(error, CodexOAuthAccountLockError::MissingIdentity);
}

#[tokio::test]
async fn codex_oauth_account_lock_releases_partial_acquisition() {
    let app = AppState::new().expect("app state should build");
    let state = AdminAppState::new(&app);
    let config = auth_config(json!({
        "provider_type": "codex",
        "account_id": "account-partial",
        "account_user_id": "account-user-partial",
        "user_id": "user-partial",
        "email": "partial@example.com"
    }));
    let keys = codex_agent_identity_account_lock_keys("provider-codex", &config);
    let held_key = keys.last().expect("account locks should not be empty");
    let held = state
        .runtime_state()
        .lock_try_acquire(held_key, "other-owner", std::time::Duration::from_secs(30))
        .await
        .expect("runtime lock should be available")
        .expect("last account lock should acquire");

    let error =
        acquire_codex_oauth_account_locks(&state, "provider-codex", &config, "partial-test")
            .await
            .expect_err("held final lock should cause contention");
    assert_eq!(error, CodexOAuthAccountLockError::Contended);

    let first_key = keys.first().expect("account locks should not be empty");
    let first = state
        .runtime_state()
        .lock_try_acquire(
            first_key,
            "verification-owner",
            std::time::Duration::from_secs(30),
        )
        .await
        .expect("runtime lock should be available")
        .expect("partially acquired account lock should have been released");
    assert!(state
        .runtime_state()
        .lock_release(&first)
        .await
        .expect("verification lock should release"));
    assert!(state
        .runtime_state()
        .lock_release(&held)
        .await
        .expect("held lock should release"));
}

#[test]
fn agent_identity_account_locks_cover_generic_user_and_email_deduplication() {
    let first = auth_config(json!({
        "provider_type": "codex",
        "agent_runtime_id": "runtime-1",
        "user_id": "user-1",
        "email": "agent@example.com"
    }));
    let second = auth_config(json!({
        "provider_type": "codex",
        "agent_runtime_id": "runtime-2",
        "user_id": "user-1",
        "email": "agent@example.com"
    }));

    let first_keys = codex_agent_identity_account_lock_keys("provider-codex", &first);
    let second_keys = codex_agent_identity_account_lock_keys("provider-codex", &second);
    let shared_keys = first_keys
        .iter()
        .filter(|key| second_keys.contains(key))
        .collect::<Vec<_>>();

    assert_eq!(shared_keys.len(), 2);
}

#[test]
fn windsurf_identity_rejects_different_account_id() {
    let new_auth_config = auth_config(json!({
        "provider_type": "windsurf",
        "account_id": "acct-ws-1",
        "email": "same@example.com"
    }));
    let existing_auth_config = auth_config(json!({
        "provider_type": "windsurf",
        "account_id": "acct-ws-2",
        "email": "same@example.com"
    }));

    assert_eq!(
        match_windsurf_provider_oauth_identity(&new_auth_config, &existing_auth_config),
        Some(false)
    );
}

#[test]
fn windsurf_identity_matches_credential_fingerprint_without_profile() {
    let new_auth_config = auth_config(json!({
        "provider_type": "windsurf",
        "auth_method": "api_key",
        "credential_fingerprint": "abcdef0123456789"
    }));
    let existing_auth_config = auth_config(json!({
        "provider_type": "windsurf",
        "auth_method": "browser",
        "credential_fingerprint": "abcdef0123456789"
    }));

    assert_eq!(
        match_windsurf_provider_oauth_identity(&new_auth_config, &existing_auth_config),
        Some(true)
    );
}

#[test]
fn windsurf_identity_does_not_match_user_supplied_email_only() {
    let new_auth_config = auth_config(json!({
        "provider_type": "windsurf",
        "auth_method": "api_key",
        "email": "same@example.com",
        "email_verified": false
    }));
    let existing_auth_config = auth_config(json!({
        "provider_type": "windsurf",
        "auth_method": "api_key",
        "email": "same@example.com",
        "email_verified": false
    }));

    assert_eq!(
        match_windsurf_provider_oauth_identity(&new_auth_config, &existing_auth_config),
        None
    );
}
