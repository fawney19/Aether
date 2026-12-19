use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;

use aether_data_contracts::repository::candidate_selection::{
    MinimalCandidateSelectionReadRepository, StoredMinimalCandidateSelectionRow,
    StoredPoolKeyCandidateRowsByKeyIdsQuery, StoredPoolKeyCandidateRowsQuery,
    StoredRequestedModelCandidateRowsQuery,
};
use aether_data_contracts::repository::global_models::{
    AdminModelAssignment, CreateAdminGlobalModelRecord, ModelAssignmentOutcome,
    StoredAdminGlobalModel, UpdateAdminGlobalModelRecord, UpsertAdminProviderModelRecord,
};
use aether_data_contracts::repository::provider_catalog::{
    StoredProviderCatalogEndpoint, StoredProviderCatalogKey, StoredProviderCatalogProvider,
};
use aether_data_runtime::repository::{
    global_models::InMemoryGlobalModelReadRepository,
    provider_catalog::InMemoryProviderCatalogReadRepository,
};
use aether_data_runtime::DataLayerError;
use async_trait::async_trait;

use crate::data::auth::GatewayAuthApiKeySnapshot;
use crate::data::GatewayDataState;
use crate::infrastructure::cache::{CandidatePageCacheKey, SchedulerAffinityTarget};
use crate::AppState;

fn sample_provider() -> StoredProviderCatalogProvider {
    StoredProviderCatalogProvider::new(
        "provider-1".to_string(),
        "Provider 1".to_string(),
        Some("https://example.com".to_string()),
        "openai".to_string(),
    )
    .expect("provider should build")
}

fn sample_endpoint() -> StoredProviderCatalogEndpoint {
    StoredProviderCatalogEndpoint::new(
        "endpoint-1".to_string(),
        "provider-1".to_string(),
        "openai:chat".to_string(),
        Some("openai".to_string()),
        Some("chat".to_string()),
        true,
    )
    .expect("endpoint should build")
    .with_transport_fields(
        "https://api.example.com/v1".to_string(),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("endpoint transport should build")
}

fn sample_key() -> StoredProviderCatalogKey {
    StoredProviderCatalogKey::new(
        "key-1".to_string(),
        "provider-1".to_string(),
        "Key 1".to_string(),
        "api_key".to_string(),
        None,
        true,
    )
    .expect("key should build")
}

fn sample_auth_snapshot() -> GatewayAuthApiKeySnapshot {
    GatewayAuthApiKeySnapshot {
        user_id: "user-1".to_string(),
        username: "alice".to_string(),
        email: None,
        user_role: "user".to_string(),
        user_auth_source: "local".to_string(),
        user_is_active: true,
        user_is_deleted: false,
        user_rate_limit: None,
        user_allowed_providers: None,
        user_allowed_api_formats: None,
        user_allowed_models: None,
        api_key_id: "api-key-1".to_string(),
        api_key_name: Some("default".to_string()),
        api_key_is_active: true,
        api_key_is_locked: false,
        api_key_is_standalone: false,
        api_key_rate_limit: None,
        api_key_concurrent_limit: None,
        api_key_expires_at_unix_secs: None,
        api_key_allowed_providers: None,
        api_key_allowed_api_formats: None,
        api_key_allowed_models: None,
        api_key_ip_rules: None,
        currently_usable: true,
    }
}

fn sample_admin_global_model() -> StoredAdminGlobalModel {
    StoredAdminGlobalModel::new(
        "global-1".to_string(),
        "gpt-5".to_string(),
        "GPT 5".to_string(),
        true,
        None,
        None,
        None,
        None,
        0,
        0,
        0,
        Some(1_711_000_000),
        Some(1_711_000_000),
    )
    .expect("global model should build")
}

fn sample_provider_model_record(
    id: &str,
    global_model_id: &str,
    is_active: bool,
) -> UpsertAdminProviderModelRecord {
    UpsertAdminProviderModelRecord::new(
        id.to_string(),
        "provider-1".to_string(),
        global_model_id.to_string(),
        "gpt-5-upstream".to_string(),
        None,
        None,
        None,
        None,
        None,
        Some(true),
        None,
        None,
        is_active,
        true,
        None,
    )
    .expect("provider model record should build")
}

#[derive(Debug, Default)]
struct ClearCountingCandidateSelectionReadRepository {
    clear_count: AtomicUsize,
}

impl ClearCountingCandidateSelectionReadRepository {
    fn clear_count(&self) -> usize {
        self.clear_count.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl MinimalCandidateSelectionReadRepository for ClearCountingCandidateSelectionReadRepository {
    fn clear_local_cache(&self) {
        self.clear_count.fetch_add(1, Ordering::SeqCst);
    }

    async fn list_for_exact_api_format(
        &self,
        _api_format: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        Ok(Vec::new())
    }

    async fn list_for_exact_api_format_and_global_model(
        &self,
        _api_format: &str,
        _global_model_name: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        Ok(Vec::new())
    }

    async fn list_for_exact_api_format_and_requested_model(
        &self,
        _api_format: &str,
        _requested_model_name: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        Ok(Vec::new())
    }

    async fn list_for_exact_api_format_and_requested_model_page(
        &self,
        _query: &StoredRequestedModelCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        Ok(Vec::new())
    }

    async fn list_pool_key_rows_for_group(
        &self,
        _query: &StoredPoolKeyCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        Ok(Vec::new())
    }

    async fn list_pool_key_rows_for_group_key_ids(
        &self,
        _query: &StoredPoolKeyCandidateRowsByKeyIdsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        Ok(Vec::new())
    }
}

#[tokio::test]
async fn admin_model_writes_invalidate_candidate_selection_cache() {
    let candidate_repository = Arc::new(ClearCountingCandidateSelectionReadRepository::default());
    let global_model_repository = Arc::new(
        InMemoryGlobalModelReadRepository::seed(Vec::new())
            .with_admin_global_models(vec![sample_admin_global_model()]),
    );
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_minimal_candidate_selection_reader_for_tests(
                candidate_repository.clone(),
            )
            .with_global_model_repository_for_tests(global_model_repository),
        );

    assert_eq!(candidate_repository.clear_count(), 0);

    let provider_model = sample_provider_model_record("model-1", "global-1", true);
    state
        .create_admin_provider_model(&provider_model)
        .await
        .expect("provider model create should succeed")
        .expect("provider model should create");
    assert_eq!(candidate_repository.clear_count(), 1);

    let disabled_provider_model = sample_provider_model_record("model-1", "global-1", false);
    state
        .update_admin_provider_model(&disabled_provider_model)
        .await
        .expect("provider model update should succeed")
        .expect("provider model should update");
    assert_eq!(candidate_repository.clear_count(), 2);

    assert!(state
        .delete_admin_provider_model("provider-1", "model-1")
        .await
        .expect("provider model delete should succeed"));
    assert_eq!(candidate_repository.clear_count(), 3);

    let created_global_model = CreateAdminGlobalModelRecord::new(
        "global-2".to_string(),
        "gpt-4.1".to_string(),
        "GPT 4.1".to_string(),
        true,
        None,
        None,
        None,
        None,
    )
    .expect("global model create record should build");
    state
        .create_admin_global_model(&created_global_model)
        .await
        .expect("global model create should succeed")
        .expect("global model should create");
    assert_eq!(candidate_repository.clear_count(), 4);

    let disabled_global_model = UpdateAdminGlobalModelRecord::new(
        "global-1".to_string(),
        "GPT 5".to_string(),
        false,
        None,
        None,
        None,
        None,
    )
    .expect("global model update record should build");
    state
        .update_admin_global_model(&disabled_global_model)
        .await
        .expect("global model update should succeed")
        .expect("global model should update");
    assert_eq!(candidate_repository.clear_count(), 5);

    assert!(state
        .delete_admin_global_model("global-2")
        .await
        .expect("global model delete should succeed"));
    assert_eq!(candidate_repository.clear_count(), 6);
}

#[tokio::test]
async fn model_batches_only_invalidate_routing_once_when_mappings_change() {
    let candidates = Arc::new(ClearCountingCandidateSelectionReadRepository::default());
    let mut other = sample_admin_global_model();
    other.id = "global-2".into();
    other.name = "second-model".into();
    let models = Arc::new(
        InMemoryGlobalModelReadRepository::seed(Vec::new())
            .with_admin_global_models([sample_admin_global_model(), other]),
    );
    let state = AppState::new()
        .expect("app state")
        .with_data_state_for_tests(
            GatewayDataState::with_minimal_candidate_selection_reader_for_tests(candidates.clone())
                .with_global_model_repository_for_tests(models),
        );
    let batch = ["global-1", "global-2", "missing"].map(|id| AdminModelAssignment {
        provider_model_id: format!("assigned-{id}"),
        provider_id: "provider-1".into(),
        global_model_id: id.into(),
    });
    let disabled = state
        .assign_admin_provider_models(&batch, false)
        .await
        .unwrap();
    assert_eq!(disabled[0], ModelAssignmentOutcome::CreationDisabled);
    assert_eq!(disabled[2], ModelAssignmentOutcome::UnknownGlobalModel);
    assert_eq!(candidates.clear_count(), 0);
    let added = state
        .assign_admin_provider_models(&batch, true)
        .await
        .unwrap();
    assert!(added[0].is_created() && added[1].is_created());
    assert_eq!(candidates.clear_count(), 1);
    let repeated = state
        .assign_admin_provider_models(&batch, true)
        .await
        .unwrap();
    assert_eq!(repeated[1], ModelAssignmentOutcome::AlreadyAssigned);
    assert_eq!(candidates.clear_count(), 1);
    let ids = [
        "global-1".to_string(),
        "global-2".to_string(),
        "missing".to_string(),
    ];
    assert_eq!(
        state.delete_admin_global_models(&ids).await.unwrap(),
        ids[..2]
    );
    assert!(state
        .delete_admin_global_models(&ids)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(candidates.clear_count(), 2);
    assert!(state
        .list_admin_provider_models_by_global_model_id("global-2")
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn provider_catalog_update_invalidates_scheduler_affinity_and_transport_snapshot_cache() {
    let provider = sample_provider();
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider.clone()],
        vec![sample_endpoint()],
        vec![sample_key()],
    ));
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_provider_catalog_repository_for_tests(repository)
                .with_encryption_key_for_tests("test-encryption-key"),
        );

    let snapshot = state
        .read_provider_transport_snapshot("provider-1", "endpoint-1", "key-1")
        .await
        .expect("provider transport should read")
        .expect("provider transport should exist");
    assert!(!snapshot.provider.keep_priority_on_conversion);

    let cache_key = "scheduler_affinity:api-key-1:openai:chat:gpt-5";
    let ttl = Duration::from_secs(300);
    state.remember_scheduler_affinity_target(
        cache_key,
        SchedulerAffinityTarget {
            provider_id: "provider-1".to_string(),
            endpoint_id: "endpoint-1".to_string(),
            key_id: "key-1".to_string(),
        },
        ttl,
        128,
    );
    assert!(state
        .read_scheduler_affinity_target(cache_key, ttl)
        .is_some());
    let initial_epoch = state.scheduler_affinity_epoch();

    let mut updated_provider = provider;
    updated_provider.keep_priority_on_conversion = true;
    updated_provider.provider_priority = -10;
    state
        .update_provider_catalog_provider(&updated_provider)
        .await
        .expect("provider update should succeed")
        .expect("provider should update");

    assert!(state.scheduler_affinity_epoch() > initial_epoch);
    assert!(state
        .read_scheduler_affinity_target(cache_key, ttl)
        .is_none());
    let snapshot = state
        .read_provider_transport_snapshot("provider-1", "endpoint-1", "key-1")
        .await
        .expect("provider transport should read after update")
        .expect("provider transport should exist after update");
    assert!(snapshot.provider.keep_priority_on_conversion);
}

#[tokio::test]
async fn provider_catalog_runtime_health_update_keeps_scheduler_affinity_and_transport_cache() {
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_provider()],
        vec![sample_endpoint()],
        vec![sample_key()],
    ));
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_provider_catalog_repository_for_tests(repository)
                .with_encryption_key_for_tests("test-encryption-key"),
        );

    let transport_before = state
        .read_provider_transport_snapshot_arc("provider-1", "endpoint-1", "key-1")
        .await
        .expect("provider transport should read")
        .expect("provider transport should exist");

    let cache_key = "scheduler_affinity:api-key-1:openai:chat:gpt-5";
    let ttl = Duration::from_secs(300);
    let target = SchedulerAffinityTarget {
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
    };
    state.remember_scheduler_affinity_target(cache_key, target.clone(), ttl, 128);
    let initial_epoch = state.scheduler_affinity_epoch();

    let health_by_format = serde_json::json!({
        "openai:chat": {
            "last_success_at_unix_secs": 1,
            "consecutive_failures": 0
        }
    });
    let updated = state
            .compare_and_update_provider_catalog_key_health_state(
                &aether_data_contracts::repository::provider_catalog::ProviderCatalogKeyHealthStateUpdate {
                    key_id: "key-1".to_string(),
                    expected_encrypted_auth_config: None,
                    expected_health_by_format: None,
                    expected_circuit_breaker_by_format: None,
                    health_by_format: Some(health_by_format),
                    circuit_breaker_by_format: None,
                },
            )
            .await
            .expect("key health update should succeed");

    assert!(updated);
    assert_eq!(state.scheduler_affinity_epoch(), initial_epoch);
    assert_eq!(
        state.read_scheduler_affinity_target(cache_key, ttl),
        Some(target)
    );
    let transport_after = state
        .read_provider_transport_snapshot_arc("provider-1", "endpoint-1", "key-1")
        .await
        .expect("provider transport should read after health update")
        .expect("provider transport should still exist");
    assert!(
        Arc::ptr_eq(&transport_before, &transport_after),
        "health-only writes must not invalidate transport configuration"
    );
}

#[tokio::test]
async fn provider_catalog_admin_health_update_invalidates_transport_when_active_changes() {
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_provider()],
        vec![sample_endpoint()],
        vec![sample_key()],
    ));
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_provider_catalog_repository_for_tests(repository)
                .with_encryption_key_for_tests("test-encryption-key"),
        );

    let transport_before = state
        .read_provider_transport_snapshot_arc("provider-1", "endpoint-1", "key-1")
        .await
        .expect("provider transport should read")
        .expect("provider transport should exist");
    assert!(transport_before.key.is_active);

    assert!(state
        .update_provider_catalog_key_health_state("key-1", false, None, None)
        .await
        .expect("administrator health update should succeed"));

    let transport_after = state
        .read_provider_transport_snapshot_arc("provider-1", "endpoint-1", "key-1")
        .await
        .expect("provider transport should read after active update")
        .expect("provider transport should still exist");
    assert!(!transport_after.key.is_active);
    assert!(!Arc::ptr_eq(&transport_before, &transport_after));
}

#[tokio::test]
async fn clearing_oauth_invalid_marker_invalidates_transport_snapshot() {
    let mut key = sample_key();
    key.auth_type = "oauth".to_string();
    key.oauth_invalid_at_unix_secs = Some(1_700_000_000);
    key.oauth_invalid_reason = Some("[REFRESH_FAILED] stale token".to_string());
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_provider()],
        vec![sample_endpoint()],
        vec![key],
    ));
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_provider_catalog_repository_for_tests(repository)
                .with_encryption_key_for_tests("test-encryption-key"),
        );

    let transport_before = state
        .read_provider_transport_snapshot_arc("provider-1", "endpoint-1", "key-1")
        .await
        .expect("provider transport should read")
        .expect("provider transport should exist");

    assert!(state
        .clear_provider_catalog_key_oauth_invalid_marker("key-1")
        .await
        .expect("OAuth invalid marker should clear"));

    let transport_after = state
        .read_provider_transport_snapshot_arc("provider-1", "endpoint-1", "key-1")
        .await
        .expect("provider transport should reload")
        .expect("provider transport should exist");
    let persisted = state
        .read_provider_catalog_keys_by_ids(&["key-1".to_string()])
        .await
        .expect("provider key should reload")
        .into_iter()
        .next()
        .expect("provider key should exist");
    assert!(persisted.oauth_invalid_at_unix_secs.is_none());
    assert!(persisted.oauth_invalid_reason.is_none());
    assert!(!Arc::ptr_eq(&transport_before, &transport_after));
}

#[tokio::test]
async fn provider_catalog_runtime_state_update_keeps_candidate_page_cache() {
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_provider()],
        vec![sample_endpoint()],
        vec![sample_key()],
    ));
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_provider_catalog_repository_for_tests(repository)
                .with_encryption_key_for_tests("test-encryption-key"),
        );

    let ttl = Duration::from_secs(300);
    let cache_key = CandidatePageCacheKey::new(
        "gpt-5",
        None,
        "openai:chat",
        true,
        &sample_auth_snapshot(),
        None,
        None,
        None,
        state.scheduler_affinity_epoch(),
        "fixed_order",
        true,
        None,
        "",
    );
    state.candidate_page_cache.insert(
        cache_key.clone(),
        Some(Arc::new(
            crate::infrastructure::cache::CandidatePageSnapshot {
                candidates: Vec::new(),
                skipped_candidates: Vec::new(),
            },
        )),
        ttl,
    );
    assert!(state.candidate_page_cache.get(&cache_key, ttl).is_some());

    let updated = state
            .update_provider_catalog_key_status_snapshot(
                &aether_data_contracts::repository::provider_catalog::ProviderCatalogKeyStatusSnapshotUpdate {
                    key_id: "key-1".to_string(),
                    status_snapshot_patch: serde_json::json!({"source": "runtime"}),
                    updated_at_unix_secs: None,
                },
            )
            .await
            .expect("runtime state update should succeed");

    assert!(updated);
    assert!(state.candidate_page_cache.get(&cache_key, ttl).is_some());
}
