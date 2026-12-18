use std::time::Duration;

use aether_runtime_state::{MemoryRuntimeStateConfig, RuntimeState};
use serde_json::json;

use super::*;

const USER_ID: &str = "user-live-0198";
const API_KEY_ID: &str = "api-key-live-0198";
const RESPONSE_ID: &str = "resp_opaque_super_secret_reference";

fn runtime_state() -> RuntimeState {
    RuntimeState::memory(MemoryRuntimeStateConfig::default())
}

fn record() -> ResponsesWebSocketContinuationRecord {
    ResponsesWebSocketContinuationRecord {
        schema_version: CONTINUATION_RECORD_SCHEMA_VERSION,
        pinned_candidate: ResponsesWebSocketPinnedCandidate::new(
            "provider-1",
            "endpoint-1",
            "key-1",
        )
        .expect("candidate"),
        client_model: "public-model".to_string(),
        provider_model: "provider-model".to_string(),
        adapter: ResponsesWebSocketAdapter::Codex,
        binding_fingerprint: [7; 32],
        normalization_fingerprint: [9; 32],
        deepseek_opaque_reasoning_replay: false,
        xai_encrypted_reasoning_replay: false,
        has_connection_local_redaction: false,
        responses_lite_static_config: Some(ResponsesLiteStaticConfig::from_response_create(
            &json!({
                "tools": [{"type": "function", "name": "lookup"}],
                "instructions": "Do not persist this plaintext"
            }),
        )),
    }
}

#[tokio::test]
async fn same_principal_gets_the_exact_pinned_candidate_and_other_principals_miss() {
    let runtime = runtime_state();
    let registry = ResponsesWebSocketContinuationRegistry::new(&runtime);
    let expected = record();
    registry
        .register(USER_ID, API_KEY_ID, RESPONSE_ID, &expected)
        .await
        .expect("register");

    let found = registry
        .lookup(USER_ID, API_KEY_ID, RESPONSE_ID)
        .await
        .expect("lookup")
        .expect("same authenticated principal must find its record");
    assert_eq!(found, expected);
    assert_eq!(found.pinned_candidate(), expected.pinned_candidate());
    for (user_id, api_key_id, response_id) in [
        ("other-user", API_KEY_ID, RESPONSE_ID),
        (USER_ID, "other-api-key", RESPONSE_ID),
        (USER_ID, API_KEY_ID, "resp_other"),
    ] {
        assert_eq!(
            registry
                .lookup(user_id, api_key_id, response_id)
                .await
                .expect("isolated lookup"),
            None
        );
    }
}

#[tokio::test]
async fn corrupt_or_unsupported_records_fail_closed() {
    let runtime = runtime_state();
    let registry = ResponsesWebSocketContinuationRegistry::new(&runtime);
    let key = continuation_registry_key(USER_ID, API_KEY_ID, RESPONSE_ID).expect("key");
    runtime
        .kv_set(&key, "not-json", Some(Duration::from_secs(60)))
        .await
        .expect("seed corrupt record");
    assert!(matches!(
        registry.lookup(USER_ID, API_KEY_ID, RESPONSE_ID).await,
        Err(ResponsesWebSocketContinuationRegistryError::CorruptRecord(
            _
        ))
    ));

    let mut unsupported = serde_json::to_value(record()).expect("serialize record");
    unsupported["schema_version"] = json!(CONTINUATION_RECORD_SCHEMA_VERSION + 1);
    runtime
        .kv_set(&key, unsupported.to_string(), Some(Duration::from_secs(60)))
        .await
        .expect("seed unsupported record");
    assert!(matches!(
        registry.lookup(USER_ID, API_KEY_ID, RESPONSE_ID).await,
        Err(ResponsesWebSocketContinuationRegistryError::InvalidRecord(
            "unsupported_schema_version"
        ))
    ));
}

#[tokio::test]
async fn expired_records_are_not_returned() {
    let runtime = runtime_state();
    let registry = ResponsesWebSocketContinuationRegistry::with_limits(
        &runtime,
        Duration::from_millis(5),
        MAX_CONTINUATION_RECORDS_PER_PRINCIPAL,
    );
    registry
        .register(USER_ID, API_KEY_ID, RESPONSE_ID, &record())
        .await
        .expect("register");
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(
        registry
            .lookup(USER_ID, API_KEY_ID, RESPONSE_ID)
            .await
            .expect("lookup"),
        None
    );
}

#[tokio::test]
async fn registry_evicts_the_oldest_record_per_authenticated_principal() {
    let runtime = runtime_state();
    let registry =
        ResponsesWebSocketContinuationRegistry::with_limits(&runtime, Duration::from_secs(60), 2);
    for response_id in ["resp_oldest", "resp_middle", "resp_newest"] {
        registry
            .register(USER_ID, API_KEY_ID, response_id, &record())
            .await
            .expect("register");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert_eq!(
        registry
            .lookup(USER_ID, API_KEY_ID, "resp_oldest")
            .await
            .expect("lookup"),
        None
    );
    for response_id in ["resp_middle", "resp_newest"] {
        assert_eq!(
            registry
                .lookup(USER_ID, API_KEY_ID, response_id)
                .await
                .expect("lookup"),
            Some(record())
        );
    }
    let index_key = continuation_registry_index_key(USER_ID, API_KEY_ID).expect("index key");
    assert_eq!(runtime.score_len(&index_key).await.expect("index len"), 2);
}

#[tokio::test]
async fn registry_retries_a_briefly_contended_principal_capacity_lock() {
    let runtime = runtime_state();
    let registry = ResponsesWebSocketContinuationRegistry::new(&runtime);
    let lock_key = continuation_registry_lock_key(USER_ID, API_KEY_ID).expect("lock key");
    let held = runtime
        .lock_try_acquire(
            &lock_key,
            "continuation-registry-contention-test",
            CONTINUATION_INDEX_LOCK_TTL,
        )
        .await
        .expect("acquire test lock")
        .expect("test lock should be uncontended");

    let release_held_lock = async {
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(runtime
            .lock_release(&held)
            .await
            .expect("release test lock"));
    };
    let expected = record();
    let (registration, ()) = tokio::join!(
        registry.register(USER_ID, API_KEY_ID, RESPONSE_ID, &expected),
        release_held_lock,
    );

    registration.expect("registration should retry until the short contention clears");
    assert!(registry
        .lookup(USER_ID, API_KEY_ID, RESPONSE_ID)
        .await
        .expect("lookup")
        .is_some());
}

#[tokio::test]
async fn same_response_id_cannot_be_rebound_to_a_different_owner_record() {
    let runtime = runtime_state();
    let registry = ResponsesWebSocketContinuationRegistry::new(&runtime);
    let original = record();
    registry
        .register(USER_ID, API_KEY_ID, RESPONSE_ID, &original)
        .await
        .expect("register");
    let mut replacement = original.clone();
    replacement.provider_model = "different-provider-model".to_string();
    assert!(matches!(
        registry
            .register(USER_ID, API_KEY_ID, RESPONSE_ID, &replacement)
            .await,
        Err(ResponsesWebSocketContinuationRegistryError::OwnershipConflict)
    ));
    assert_eq!(
        registry
            .lookup(USER_ID, API_KEY_ID, RESPONSE_ID)
            .await
            .expect("lookup"),
        Some(original)
    );
}

#[test]
fn registry_key_is_length_delimited_hashed_and_contains_no_plaintext() {
    let key = continuation_registry_key(USER_ID, API_KEY_ID, RESPONSE_ID).expect("key");
    assert!(key.starts_with(CONTINUATION_KEY_PREFIX));
    assert_eq!(key.len(), CONTINUATION_KEY_PREFIX.len() + 64);
    for secret in [USER_ID, API_KEY_ID, RESPONSE_ID, "super_secret_reference"] {
        assert!(!key.contains(secret));
    }
    let index_key = continuation_registry_index_key(USER_ID, API_KEY_ID).expect("index key");
    for secret in [USER_ID, API_KEY_ID] {
        assert!(!index_key.contains(secret));
    }
    assert_ne!(
        continuation_registry_key("ab", "c", "d").expect("key"),
        continuation_registry_key("a", "bc", "d").expect("key")
    );
}

#[test]
fn invalid_or_oversized_identity_never_produces_a_cache_key() {
    for (user_id, api_key_id, response_id) in [
        ("", API_KEY_ID, RESPONSE_ID),
        (USER_ID, "", RESPONSE_ID),
        (USER_ID, API_KEY_ID, ""),
    ] {
        assert!(continuation_registry_key(user_id, api_key_id, response_id).is_err());
    }
    let oversized = "x".repeat(MAX_RESPONSES_WEBSOCKET_RESPONSE_ID_BYTES + 1);
    assert!(continuation_registry_key(USER_ID, API_KEY_ID, &oversized).is_err());
}

#[test]
fn serialized_record_contains_only_digests_for_static_and_binding_state() {
    let serialized = serde_json::to_string(&record()).expect("serialize");
    for plaintext in [
        RESPONSE_ID,
        "Do not persist this plaintext",
        "lookup",
        "upstream-oauth-token",
    ] {
        assert!(!serialized.contains(plaintext));
    }
    let decoded: ResponsesWebSocketContinuationRecord =
        serde_json::from_str(&serialized).expect("deserialize");
    assert_eq!(decoded, record());
}

#[test]
fn serialized_record_preserves_xai_replay_policy_and_reads_legacy_records() {
    let mut expected = record();
    expected.xai_encrypted_reasoning_replay = true;
    let mut serialized = serde_json::to_value(&expected).unwrap();
    let decoded: ResponsesWebSocketContinuationRecord =
        serde_json::from_value(serialized.clone()).unwrap();
    assert_eq!(
        decoded.reasoning_replay_policy(),
        crate::execution::serving::OpenAiResponsesReasoningReplayPolicy::XaiEncrypted
    );
    serialized
        .as_object_mut()
        .unwrap()
        .remove("xai_encrypted_reasoning_replay");
    let legacy: ResponsesWebSocketContinuationRecord = serde_json::from_value(serialized).unwrap();
    assert_eq!(
        legacy.reasoning_replay_policy(),
        crate::execution::serving::OpenAiResponsesReasoningReplayPolicy::OpenAiItemIds
    );
}

#[test]
fn serialized_record_preserves_only_the_server_derived_reasoning_replay_policy_bit() {
    let mut expected = record();
    expected.deepseek_opaque_reasoning_replay = true;

    let serialized = serde_json::to_string(&expected).expect("serialize");
    let decoded: ResponsesWebSocketContinuationRecord =
        serde_json::from_str(&serialized).expect("deserialize");
    assert_eq!(
        decoded.reasoning_replay_policy(),
        crate::execution::serving::OpenAiResponsesReasoningReplayPolicy::DeepSeekOpaque
    );

    let mut legacy = serde_json::to_value(&expected).expect("serialize legacy fixture");
    legacy
        .as_object_mut()
        .expect("record is an object")
        .remove("deepseek_opaque_reasoning_replay");
    let legacy: ResponsesWebSocketContinuationRecord =
        serde_json::from_value(legacy).expect("legacy record should remain readable");
    assert_eq!(
        legacy.reasoning_replay_policy(),
        crate::execution::serving::OpenAiResponsesReasoningReplayPolicy::OpenAiItemIds,
        "old records must fail closed instead of inferring trust from request shape"
    );
}

#[test]
fn record_derives_deepseek_replay_policy_from_the_bound_normalization() {
    let decision: crate::execution::serving::AiExecutionDecision = serde_json::from_value(json!({
        "action": "local",
        "provider_id": "provider-1",
        "endpoint_id": "endpoint-1",
        "key_id": "key-1",
        "upstream_url": "https://api.deepseek.com/v1/responses",
        "provider_request_headers": {}
    }))
    .expect("minimal decision");
    let adapter = super::super::adapter::resolve_responses_websocket_adapter(
        ResponsesWebSocketAdapter::Standard,
    );
    let binding =
        UpstreamBindingIdentity::from_decision(adapter, &decision).expect("binding identity");
    let normalization = ResponsesWebSocketBodyNormalization::for_tests("deepseek-reasoner")
        .with_reasoning_replay_policy_for_tests(
            crate::execution::serving::OpenAiResponsesReasoningReplayPolicy::DeepSeekOpaque,
        );
    let record = ResponsesWebSocketContinuationRecord::from_binding(
        ResponsesWebSocketPinnedCandidate::new("provider-1", "endpoint-1", "key-1")
            .expect("pinned candidate"),
        "public-model",
        "deepseek-reasoner",
        &binding,
        &normalization,
        false,
        None,
    )
    .expect("continuation record");

    assert_eq!(
        record.reasoning_replay_policy(),
        crate::execution::serving::OpenAiResponsesReasoningReplayPolicy::DeepSeekOpaque
    );
}
