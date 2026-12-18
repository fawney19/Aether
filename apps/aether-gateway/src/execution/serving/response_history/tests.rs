use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;
use aether_runtime_state::{MemoryRuntimeStateConfig, RuntimeState};
use serde_json::json;
use sha2::{Digest, Sha256};

use super::{
    hydrate_openai_response_history, persist_response_history_record, ResponseHistoryRecord,
};
use crate::data::GatewayDataState;
use crate::execution::serving::response_history_storage_key;
use crate::AppState;

fn response_history_test_state() -> AppState {
    AppState::new()
        .expect("test state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled().with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        )
        .with_runtime_state(Arc::new(RuntimeState::memory(
            MemoryRuntimeStateConfig::default(),
        )))
}

fn response_history_payload(response_id: &str, scope: &str, marker: &str) -> String {
    let expires_at_unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .saturating_add(3600);
    json!({
        "version": 1,
        "response_id": response_id,
        "scope_fingerprint": format!("{:x}", Sha256::digest(scope.trim().as_bytes())),
        "expires_at_unix_secs": expires_at_unix_secs,
        "transcript": [{"type": "message", "content": marker}],
    })
    .to_string()
}

#[tokio::test]
async fn response_history_is_encrypted_at_rest_and_hydrates() {
    let state = response_history_test_state();
    let response_id = "resp_gateway_encrypted_history_v1";
    let scope = "response-history-encrypted-scope";
    let marker = "private-response-history-marker";
    let storage_key = response_history_storage_key(response_id, Some(scope));
    let payload = response_history_payload(response_id, scope, marker);

    persist_response_history_record(
        &state,
        ResponseHistoryRecord {
            storage_key: storage_key.clone(),
            payload,
            ttl: Duration::from_secs(6 * 60 * 60),
        },
    )
    .await;

    let stored = state
        .runtime_kv_get(&storage_key)
        .await
        .expect("history lookup should succeed")
        .expect("history should be persisted");
    assert!(crate::api::handlers::shared::runtime_secret_payload_is_sealed(&stored));
    assert!(!stored.contains(marker));

    hydrate_openai_response_history(
        &state,
        &json!({"previous_response_id": response_id}),
        "openai:responses",
        "openai:chat",
        scope,
    )
    .await
    .expect("encrypted history should hydrate");
    assert!(crate::execution::serving::response_history_is_loaded(
        response_id,
        Some(scope)
    ));
}

#[tokio::test]
async fn response_history_reader_rejects_and_deletes_legacy_plaintext() {
    let state = response_history_test_state();
    let response_id = "resp_gateway_legacy_history_v1";
    let scope = "response-history-legacy-scope";
    let storage_key = response_history_storage_key(response_id, Some(scope));
    let payload = response_history_payload(response_id, scope, "legacy-private-history");
    state
        .runtime_kv_setex(&storage_key, &payload, 6 * 60 * 60)
        .await
        .expect("legacy history should store");

    let result = hydrate_openai_response_history(
        &state,
        &json!({"previous_response_id": response_id}),
        "openai:responses",
        "openai:chat",
        scope,
    )
    .await;
    assert!(result.is_err());
    assert!(!crate::execution::serving::response_history_is_loaded(
        response_id,
        Some(scope)
    ));
    assert!(state
        .runtime_kv_get(&storage_key)
        .await
        .expect("history lookup should succeed")
        .is_none());
}
