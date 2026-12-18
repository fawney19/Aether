use super::{
    acquire_provider_agent_identity_import_locks, codex_agent_identity_import_auth_configs,
    provider_agent_identity_import_lock_key, provider_agent_identity_import_lock_keys,
    release_provider_agent_identity_import_locks, renew_provider_agent_identity_import_locks,
};
use crate::api::handlers::admin::request::AdminAppState;
use crate::AppState;
use serde_json::json;

fn agent_identity(runtime_id: &str) -> serde_json::Value {
    json!({
        "auth_mode": "agentIdentity",
        "agent_runtime_id": runtime_id,
        "agent_private_key": "MC4CAQAwBQYDK2VwBCIEIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "task_id": format!("task-{runtime_id}"),
        "account_id": "account-1",
        "user_id": "user-1",
        "email": "agent@example.com"
    })
}

#[test]
fn dedicated_import_accepts_root_array_and_sub2api_agent_identities() {
    let single = agent_identity("runtime-1");
    assert_eq!(
        codex_agent_identity_import_auth_configs(&single.to_string())
            .expect("single Agent Identity should parse")
            .len(),
        1
    );

    let array = json!([agent_identity("runtime-1"), agent_identity("runtime-2")]);
    assert_eq!(
        codex_agent_identity_import_auth_configs(&array.to_string())
            .expect("Agent Identity array should parse")
            .len(),
        2
    );

    let sub2api = json!({
        "type": "sub2api-data",
        "accounts": [
            {
                "name": "agent-1@example.com",
                "platform": "openai",
                "credentials": agent_identity("runtime-1")
            },
            {
                "name": "agent-2@example.com",
                "platform": "openai",
                "credentials": agent_identity("runtime-2")
            },
            {
                "name": "ignored@example.com",
                "platform": "anthropic",
                "credentials": { "access_token": "ignored" }
            }
        ]
    });
    assert_eq!(
        codex_agent_identity_import_auth_configs(&sub2api.to_string())
            .expect("sub2api Agent Identity export should parse")
            .len(),
        2
    );
}

#[test]
fn dedicated_import_rejects_mixed_and_invalid_entries() {
    let mixed = json!([
        agent_identity("runtime-1"),
        { "refresh_token": "refresh-token" }
    ]);
    assert!(codex_agent_identity_import_auth_configs(&mixed.to_string()).is_err());

    let invalid = json!({
        "auth_mode": "agentIdentity",
        "agent_runtime_id": "runtime-invalid",
        "agent_private_key": "not-a-pkcs8-key"
    });
    assert!(codex_agent_identity_import_auth_configs(&invalid.to_string()).is_err());
    assert!(codex_agent_identity_import_auth_configs("[]").is_err());
}

#[test]
fn agent_identity_import_lock_key_is_scoped_to_provider_and_runtime() {
    let first = provider_agent_identity_import_lock_key("provider-a", "runtime-1");
    assert_eq!(
        first,
        provider_agent_identity_import_lock_key("provider-a", "runtime-1")
    );
    assert_ne!(
        first,
        provider_agent_identity_import_lock_key("provider-b", "runtime-1")
    );
    assert_ne!(
        first,
        provider_agent_identity_import_lock_key("provider-a", "runtime-2")
    );
}

#[test]
fn agent_identity_imports_with_distinct_runtimes_share_account_lock_keys() {
    let first = codex_agent_identity_import_auth_configs(&agent_identity("runtime-1").to_string())
        .expect("first Agent Identity should parse");
    let second = codex_agent_identity_import_auth_configs(&agent_identity("runtime-2").to_string())
        .expect("second Agent Identity should parse");
    let first_keys = provider_agent_identity_import_lock_keys("provider-a", &first);
    let second_keys = provider_agent_identity_import_lock_keys("provider-a", &second);

    assert!(first_keys.iter().any(|key| second_keys.contains(key)));
    assert!(
        first_keys.contains(&provider_agent_identity_import_lock_key(
            "provider-a",
            "runtime-1"
        ))
    );
    assert!(
        second_keys.contains(&provider_agent_identity_import_lock_key(
            "provider-a",
            "runtime-2"
        ))
    );
}

#[tokio::test]
async fn agent_identity_import_runtime_lock_releases_after_contention() {
    let app = AppState::new().expect("app state should build");
    let state = AdminAppState::new(&app);
    let lock_keys = vec![provider_agent_identity_import_lock_key(
        "provider-a",
        "runtime-1",
    )];
    let first = acquire_provider_agent_identity_import_locks(
        &state,
        "provider-a",
        &lock_keys,
        "agent-identity-task-1",
    )
    .await
    .expect("first lock should acquire");
    let second = acquire_provider_agent_identity_import_locks(
        &state,
        "provider-a",
        &lock_keys,
        "agent-identity-task-2",
    )
    .await
    .expect_err("second lock should be rejected");
    assert_eq!(second.status(), axum::http::StatusCode::CONFLICT);
    release_provider_agent_identity_import_locks(&state, first).await;
    let third = acquire_provider_agent_identity_import_locks(
        &state,
        "provider-a",
        &lock_keys,
        "agent-identity-task-3",
    )
    .await
    .expect("lock should be reusable after release");
    release_provider_agent_identity_import_locks(&state, third).await;
}

#[tokio::test]
async fn agent_identity_import_partial_lock_failure_releases_acquired_leases() {
    let app = AppState::new().expect("app state should build");
    let state = AdminAppState::new(&app);
    let held = state
        .runtime_state()
        .lock_try_acquire("z-held", "other-task", std::time::Duration::from_secs(30))
        .await
        .expect("runtime lock should be available")
        .expect("held lock should acquire");
    let lock_keys = vec!["a-free".to_string(), "z-held".to_string()];

    let response = acquire_provider_agent_identity_import_locks(
        &state,
        "provider-a",
        &lock_keys,
        "agent-identity-task-partial",
    )
    .await
    .expect_err("second lock should cause contention");
    assert_eq!(response.status(), axum::http::StatusCode::CONFLICT);

    let free = state
        .runtime_state()
        .lock_try_acquire(
            "a-free",
            "verification-task",
            std::time::Duration::from_secs(30),
        )
        .await
        .expect("runtime lock should be available")
        .expect("partially acquired lock should have been released");
    assert!(state
        .runtime_state()
        .lock_release(&free)
        .await
        .expect("free lock should release"));
    assert!(state
        .runtime_state()
        .lock_release(&held)
        .await
        .expect("held lock should release"));
}

#[tokio::test]
async fn agent_identity_import_lock_renewal_extends_all_leases() {
    let app = AppState::new().expect("app state should build");
    let state = AdminAppState::new(&app);
    let lease = state
        .runtime_state()
        .lock_try_acquire(
            "renewed-agent-lock",
            "agent-identity-task-renew",
            std::time::Duration::from_secs(1),
        )
        .await
        .expect("runtime lock should be available")
        .expect("lock should acquire");
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    renew_provider_agent_identity_import_locks(
        &state,
        std::slice::from_ref(&lease),
        std::time::Duration::from_secs(2),
    )
    .await
    .expect("lock should renew");
    tokio::time::sleep(std::time::Duration::from_millis(1_000)).await;

    let contender = state
        .runtime_state()
        .lock_try_acquire(
            "renewed-agent-lock",
            "contending-task",
            std::time::Duration::from_secs(1),
        )
        .await
        .expect("runtime lock should be available");
    assert!(contender.is_none(), "renewed lease should still be held");
    release_provider_agent_identity_import_locks(&state, vec![lease]).await;
}
