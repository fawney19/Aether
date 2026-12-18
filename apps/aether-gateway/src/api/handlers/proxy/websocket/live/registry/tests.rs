use aether_runtime_state::{MemoryRuntimeStateConfig, RuntimeState};

use super::*;

fn runtime_state() -> Arc<RuntimeState> {
    Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()))
}

fn binding(client_model: &str) -> LiveCallBinding {
    LiveCallBinding {
        schema_version: SCHEMA_VERSION,
        pinned_candidate: ResponsesWebSocketPinnedCandidate::new(
            "provider-1",
            "endpoint-1",
            "key-1",
        )
        .unwrap(),
        client_model: client_model.to_string(),
        provider_model: "provider-model".to_string(),
        auth_mode: LiveAuthMode::ChatGptOauth,
        routing_fingerprint: "a".repeat(64),
        created_at_unix_ms: now_unix_ms(),
    }
}

fn provider_outbound_context(logical_turn_id: &str) -> ProviderOutboundRequestContext {
    ProviderOutboundRequestContext::new(logical_turn_id, 1_700_000_000_123)
        .with_original_turn_id("client-turn")
        .with_original_client_session_id("client-session")
        .with_original_prompt_cache_key("client-cache")
}

fn candidate_for_binding(binding: &LiveCallBinding) -> PlannedLiveCandidate {
    let execution: crate::execution::serving::AiExecutionDecision =
        serde_json::from_value(serde_json::json!({
            "action": "stream",
            "provider_id": binding.pinned_candidate.provider_id(),
            "endpoint_id": binding.pinned_candidate.endpoint_id(),
            "key_id": binding.pinned_candidate.key_id(),
            "provider_type": "codex",
            "upstream_url": "https://chatgpt.com/backend-api/codex/responses"
        }))
        .unwrap();
    PlannedLiveCandidate {
        execution,
        pinned_candidate: binding.pinned_candidate.clone(),
        provider_outbound_context: ProviderOutboundRequestContext::new("test-live-turn", 1),
        client_model: binding.client_model.clone(),
        provider_model: binding.provider_model.clone(),
        auth_mode: binding.auth_mode,
        routing_fingerprint: binding.routing_fingerprint.clone(),
    }
}

#[tokio::test]
async fn binding_is_scoped_to_the_authenticated_principal() {
    let state = runtime_state();
    let registry = LiveCallRegistry::new(Arc::clone(&state));
    registry
        .register(
            "user-1",
            "api-key-1",
            "rtc_secret",
            &binding("global"),
            None,
        )
        .await
        .unwrap();
    assert!(registry
        .lookup("user-1", "api-key-1", "rtc_secret")
        .await
        .unwrap()
        .is_some());
    assert!(registry
        .lookup("user-2", "api-key-1", "rtc_secret")
        .await
        .unwrap()
        .is_none());
    assert!(registry
        .lookup("user-1", "api-key-2", "rtc_secret")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn provider_outbound_context_round_trips_in_companion_record() {
    let state = runtime_state();
    let registry = LiveCallRegistry::new(Arc::clone(&state));
    let binding = binding("global");
    let context = provider_outbound_context("logical-live-turn");
    registry
        .register("user", "key", "rtc_context", &binding, Some(&context))
        .await
        .unwrap();

    let record = registry
        .lookup("user", "key", "rtc_context")
        .await
        .unwrap()
        .expect("binding should exist");
    assert_eq!(record.binding(), &binding);
    assert_eq!(record.provider_outbound_context(), Some(&context));

    let key = record_key("user", "key", "rtc_context").unwrap();
    let serialized_binding = state.kv_get(key.as_str()).await.unwrap().unwrap();
    let strict_v2 = serde_json::from_str::<LiveCallBinding>(&serialized_binding).unwrap();
    assert_eq!(strict_v2, binding);
    assert!(!serialized_binding.contains("provider_outbound_context"));
    assert!(!serialized_binding.contains("logical_turn_id"));
}

#[test]
fn bounded_context_fields_fit_the_companion_record_budget() {
    let binding = binding("global");
    let value = "x".repeat(PROVIDER_OUTBOUND_CONTEXT_MAX_VALUE_BYTES);
    let context = ProviderOutboundRequestContext::new(value.clone(), 1)
        .with_original_turn_id(value.clone())
        .with_original_client_session_id(value.clone())
        .with_original_prompt_cache_key(value);
    let record = LiveProviderOutboundContextRecord::from_context(&binding, &context)
        .expect("bounded context should be valid");
    let serialized = serde_json::to_string(&record).expect("context should serialize");
    assert!(serialized.len() <= MAX_SERIALIZED_CONTEXT_BYTES);
}

#[tokio::test]
async fn legacy_binding_without_companion_context_still_loads() {
    let state = runtime_state();
    let registry = LiveCallRegistry::new(Arc::clone(&state));
    registry
        .register("user", "key", "rtc_legacy", &binding("global"), None)
        .await
        .unwrap();

    let record = registry
        .lookup("user", "key", "rtc_legacy")
        .await
        .unwrap()
        .expect("legacy binding should exist");
    assert!(record.provider_outbound_context().is_none());
}

#[tokio::test]
async fn corrupt_or_mismatched_companion_context_is_rejected() {
    let state = runtime_state();
    let registry = LiveCallRegistry::new(Arc::clone(&state));
    let binding = binding("global");
    let context = provider_outbound_context("logical-live-turn");
    registry
        .register("user", "key", "rtc_corrupt", &binding, Some(&context))
        .await
        .unwrap();
    let key = record_key("user", "key", "rtc_corrupt").unwrap();
    let context_key = context_key(key.as_str()).unwrap();
    state
        .kv_set(
            context_key.as_str(),
            "not-json",
            Some(Duration::from_secs(60)),
        )
        .await
        .unwrap();
    assert!(matches!(
        registry.lookup("user", "key", "rtc_corrupt").await,
        Err(LiveCallRegistryError::CorruptRecord(_))
    ));

    let mut mismatch = LiveProviderOutboundContextRecord::from_context(&binding, &context)
        .expect("context should be valid");
    mismatch.binding_created_at_unix_ms = mismatch.binding_created_at_unix_ms.saturating_add(1);
    state
        .kv_set(
            context_key.as_str(),
            serde_json::to_string(&mismatch).unwrap(),
            Some(Duration::from_secs(60)),
        )
        .await
        .unwrap();
    assert!(matches!(
        registry.lookup("user", "key", "rtc_corrupt").await,
        Err(LiveCallRegistryError::InvalidRecord(
            "context_binding_mismatch"
        ))
    ));
}

#[tokio::test]
async fn capacity_evicts_the_oldest_binding() {
    let state = runtime_state();
    let registry = LiveCallRegistry::with_limits(Arc::clone(&state), Duration::from_secs(60), 2);
    let context = provider_outbound_context("logical-live-turn");
    for call_id in ["rtc_1", "rtc_2", "rtc_3"] {
        registry
            .register("user", "key", call_id, &binding(call_id), Some(&context))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert!(registry
        .lookup("user", "key", "rtc_1")
        .await
        .unwrap()
        .is_none());
    let evicted_key = record_key("user", "key", "rtc_1").unwrap();
    assert!(state
        .kv_get(context_key(evicted_key.as_str()).unwrap().as_str())
        .await
        .unwrap()
        .is_none());
    assert!(registry
        .lookup("user", "key", "rtc_2")
        .await
        .unwrap()
        .is_some());
    assert!(registry
        .lookup("user", "key", "rtc_3")
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn ttl_expiry_removes_a_binding() {
    let state = runtime_state();
    let registry = LiveCallRegistry::with_limits(Arc::clone(&state), Duration::from_millis(5), 2);
    let context = provider_outbound_context("logical-live-turn");
    registry
        .register(
            "user",
            "key",
            "rtc_expiring",
            &binding("global"),
            Some(&context),
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(registry
        .lookup("user", "key", "rtc_expiring")
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        registry
            .lookup_with_status("user", "key", "rtc_expiring")
            .await
            .unwrap(),
        LiveCallLookup::Expired
    );
    let expired_key = record_key("user", "key", "rtc_expiring").unwrap();
    assert!(state
        .kv_get(context_key(expired_key.as_str()).unwrap().as_str())
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn orphan_companion_does_not_block_a_new_binding() {
    let state = runtime_state();
    let registry = LiveCallRegistry::new(Arc::clone(&state));
    let old_binding = binding("old");
    let old_context = provider_outbound_context("old-turn");
    let key = record_key("user", "key", "rtc_reused").unwrap();
    let context_storage_key = context_key(key.as_str()).unwrap();
    let old_record =
        LiveProviderOutboundContextRecord::from_context(&old_binding, &old_context).unwrap();
    state
        .kv_set(
            context_storage_key.as_str(),
            serde_json::to_string(&old_record).unwrap(),
            Some(Duration::from_secs(60)),
        )
        .await
        .unwrap();

    let new_binding = binding("new");
    let new_context = provider_outbound_context("new-turn");
    registry
        .register(
            "user",
            "key",
            "rtc_reused",
            &new_binding,
            Some(&new_context),
        )
        .await
        .unwrap();

    let record = registry
        .lookup("user", "key", "rtc_reused")
        .await
        .unwrap()
        .expect("new binding should be committed");
    assert_eq!(record.binding(), &new_binding);
    assert_eq!(record.provider_outbound_context(), Some(&new_context));
}

#[tokio::test]
async fn an_existing_call_id_cannot_be_rebound_to_another_candidate() {
    let state = runtime_state();
    let registry = LiveCallRegistry::new(Arc::clone(&state));
    let original = binding("global-a");
    registry
        .register("user", "key", "rtc_shared", &original, None)
        .await
        .unwrap();

    assert!(matches!(
        registry
            .register("user", "key", "rtc_shared", &binding("global-b"), None,)
            .await,
        Err(LiveCallRegistryError::OwnershipConflict)
    ));
    assert_eq!(
        registry.lookup("user", "key", "rtc_shared").await.unwrap(),
        Some(LiveCallRecord {
            binding: original,
            provider_outbound_context: None,
        })
    );
}

#[test]
fn routing_fingerprint_drift_invalidates_the_pinned_binding() {
    let binding = binding("global");
    let mut candidate = candidate_for_binding(&binding);
    assert!(binding.matches_candidate(&candidate));

    candidate.routing_fingerprint = "b".repeat(64);
    assert!(!binding.matches_candidate(&candidate));
}

#[test]
fn registry_keys_hash_principal_and_raw_call_identifiers() {
    let record = record_key("user-private", "key-private", "rtc-private").unwrap();
    let index = index_key("user-private", "key-private").unwrap();
    let sideband = sideband_lock_key("user-private", "key-private", "rtc-private").unwrap();
    for value in [&record, &index, &sideband] {
        assert!(!value.contains("user-private"));
        assert!(!value.contains("key-private"));
        assert!(!value.contains("rtc-private"));
    }
    assert_eq!(record.len(), RECORD_PREFIX.len() + 64);
    assert_eq!(index.len(), INDEX_PREFIX.len() + 64);
    assert_eq!(sideband.len(), SIDEBAND_LOCK_PREFIX.len() + 64);
}

#[tokio::test]
async fn sideband_attachment_is_exclusive_and_release_allows_reconnect() {
    let state = runtime_state();
    let registry = LiveCallRegistry::new(Arc::clone(&state));
    let mut first = registry
        .acquire_sideband_attachment("user", "key", "rtc_attach")
        .await
        .unwrap();

    assert!(matches!(
        registry
            .acquire_sideband_attachment("user", "key", "rtc_attach")
            .await,
        Err(LiveCallRegistryError::SidebandAlreadyAttached)
    ));
    assert!(first.release().await.unwrap());

    let mut reconnected = registry
        .acquire_sideband_attachment("user", "key", "rtc_attach")
        .await
        .unwrap();
    assert!(reconnected.release().await.unwrap());
}

#[tokio::test]
async fn sideband_attachment_auto_renewal_starts_at_acquisition() {
    let state = runtime_state();
    let registry = LiveCallRegistry::new(Arc::clone(&state));
    let mut held = registry
        .acquire_sideband_attachment_with_ttl("user", "key", "rtc_renew", Duration::from_secs(2))
        .await
        .unwrap();

    // Keep waking the single-thread test runtime while crossing the
    // original TTL. Very small sub-second TTLs are not representative of
    // the production 30-second lease and become scheduler-flaky on loaded
    // CI hosts.
    for _ in 0..25 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(held.loss(), None);
    }
    assert!(matches!(
        registry
            .acquire_sideband_attachment("user", "key", "rtc_renew")
            .await,
        Err(LiveCallRegistryError::SidebandAlreadyAttached)
    ));
    assert!(held.release().await.unwrap());
}

#[tokio::test]
async fn expired_owner_cannot_release_a_successor_sideband_lease() {
    let state = runtime_state();
    let registry = LiveCallRegistry::new(Arc::clone(&state));
    let mut expired = registry
        .acquire_sideband_attachment_with_ttl(
            "user",
            "key",
            "rtc_fenced",
            Duration::from_millis(25),
        )
        .await
        .unwrap();
    expired.stop_renewal().await;
    tokio::time::sleep(Duration::from_millis(75)).await;

    let mut successor = registry
        .acquire_sideband_attachment("user", "key", "rtc_fenced")
        .await
        .unwrap();
    assert!(!expired.release().await.unwrap());
    assert!(matches!(
        registry
            .acquire_sideband_attachment("user", "key", "rtc_fenced")
            .await,
        Err(LiveCallRegistryError::SidebandAlreadyAttached)
    ));
    assert!(successor.release().await.unwrap());
}

#[tokio::test]
async fn invalid_call_identity_is_rejected_before_storage() {
    let state = runtime_state();
    let registry = LiveCallRegistry::new(Arc::clone(&state));
    for call_id in [".", "..", "rtc/escape"] {
        assert!(matches!(
            registry
                .register("user", "key", call_id, &binding("global"), None)
                .await,
            Err(LiveCallRegistryError::InvalidIdentity("invalid_call_id"))
        ));
        assert!(matches!(
            registry
                .acquire_sideband_attachment("user", "key", call_id)
                .await,
            Err(LiveCallRegistryError::InvalidIdentity("invalid_call_id"))
        ));
    }
}

#[test]
fn register_commit_classification_is_fail_closed() {
    let success = Ok(());
    assert_eq!(
        classify_register_commit(&success, false),
        RegisterCommitState::Direct
    );

    let storage_error = Err(LiveCallRegistryError::Storage(
        aether_runtime_state::DataLayerError::UnexpectedValue("injected".to_string()),
    ));
    assert_eq!(
        classify_register_commit(&storage_error, true),
        RegisterCommitState::VerifiedAfterError
    );
    assert_eq!(
        classify_register_commit(&storage_error, false),
        RegisterCommitState::Uncommitted
    );

    let ownership_conflict = Err(LiveCallRegistryError::OwnershipConflict);
    assert_eq!(
        classify_register_commit(&ownership_conflict, true),
        RegisterCommitState::Uncommitted
    );
}

#[tokio::test]
async fn exact_commit_verification_requires_a_valid_identical_binding() {
    let state = runtime_state();
    let registry = LiveCallRegistry::new(Arc::clone(&state));
    let key = record_key("user", "key", "rtc_verify").unwrap();
    let context_storage_key = context_key(key.as_str()).unwrap();
    let expected = binding("global");

    assert!(
        !registry
            .exact_binding_is_committed(key.as_str(), context_storage_key.as_str(), &expected, None)
            .await
    );

    state
        .kv_set(key.as_str(), "{not-json".to_string(), None)
        .await
        .unwrap();
    assert!(
        !registry
            .exact_binding_is_committed(key.as_str(), context_storage_key.as_str(), &expected, None)
            .await
    );

    state
        .kv_set(
            key.as_str(),
            serde_json::to_string(&binding("different")).unwrap(),
            None,
        )
        .await
        .unwrap();
    assert!(
        !registry
            .exact_binding_is_committed(key.as_str(), context_storage_key.as_str(), &expected, None)
            .await
    );

    state
        .kv_set(
            key.as_str(),
            serde_json::to_string(&expected).unwrap(),
            None,
        )
        .await
        .unwrap();
    assert!(
        registry
            .exact_binding_is_committed(key.as_str(), context_storage_key.as_str(), &expected, None)
            .await
    );
}
