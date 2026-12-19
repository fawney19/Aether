use super::*;

use std::sync::Arc;

use aether_data_contracts::repository::pool_scores::PoolMemberIdentity;
use aether_data_contracts::repository::provider_catalog::{
    ProviderCatalogKeyListQuery, ProviderCatalogReadRepository,
    StoredProviderCatalogKeyMaintenanceSummary, StoredProviderCatalogKeyPage,
    StoredProviderCatalogKeyStats,
};
use aether_data_contracts::DataLayerError;
use aether_data_runtime::repository::pool_scores::InMemoryPoolMemberScoreRepository;
use aether_data_runtime::repository::provider_catalog::InMemoryProviderCatalogReadRepository;
use serde_json::json;

use crate::data::GatewayDataState;

struct NoWideKeyProviderCatalogReadRepository {
    inner: InMemoryProviderCatalogReadRepository,
}

impl NoWideKeyProviderCatalogReadRepository {
    fn seed(
        providers: Vec<StoredProviderCatalogProvider>,
        endpoints: Vec<StoredProviderCatalogEndpoint>,
        keys: Vec<StoredProviderCatalogKey>,
    ) -> Self {
        Self {
            inner: InMemoryProviderCatalogReadRepository::seed(providers, endpoints, keys),
        }
    }
}

#[async_trait::async_trait]
impl ProviderCatalogReadRepository for NoWideKeyProviderCatalogReadRepository {
    async fn list_providers(
        &self,
        active_only: bool,
    ) -> Result<Vec<StoredProviderCatalogProvider>, DataLayerError> {
        self.inner.list_providers(active_only).await
    }

    async fn list_providers_by_ids(
        &self,
        provider_ids: &[String],
    ) -> Result<Vec<StoredProviderCatalogProvider>, DataLayerError> {
        self.inner.list_providers_by_ids(provider_ids).await
    }

    async fn list_endpoints_by_ids(
        &self,
        endpoint_ids: &[String],
    ) -> Result<Vec<StoredProviderCatalogEndpoint>, DataLayerError> {
        self.inner.list_endpoints_by_ids(endpoint_ids).await
    }

    async fn list_endpoints_by_provider_ids(
        &self,
        provider_ids: &[String],
    ) -> Result<Vec<StoredProviderCatalogEndpoint>, DataLayerError> {
        self.inner
            .list_endpoints_by_provider_ids(provider_ids)
            .await
    }

    async fn list_keys_by_ids(
        &self,
        key_ids: &[String],
    ) -> Result<Vec<StoredProviderCatalogKey>, DataLayerError> {
        self.inner.list_keys_by_ids(key_ids).await
    }

    async fn list_keys_by_provider_ids(
        &self,
        _provider_ids: &[String],
    ) -> Result<Vec<StoredProviderCatalogKey>, DataLayerError> {
        panic!("pool score rebuild should not read full provider key lists");
    }

    async fn has_active_key_capability(&self, capability: &str) -> Result<bool, DataLayerError> {
        self.inner.has_active_key_capability(capability).await
    }

    async fn list_key_summaries_by_provider_ids(
        &self,
        provider_ids: &[String],
    ) -> Result<Vec<StoredProviderCatalogKey>, DataLayerError> {
        self.inner
            .list_key_summaries_by_provider_ids(provider_ids)
            .await
    }

    async fn list_key_maintenance_summaries_by_provider_ids(
        &self,
        provider_ids: &[String],
    ) -> Result<Vec<StoredProviderCatalogKeyMaintenanceSummary>, DataLayerError> {
        self.inner
            .list_key_maintenance_summaries_by_provider_ids(provider_ids)
            .await
    }

    async fn list_keys_page(
        &self,
        query: &ProviderCatalogKeyListQuery,
    ) -> Result<StoredProviderCatalogKeyPage, DataLayerError> {
        self.inner.list_keys_page(query).await
    }

    async fn list_key_stats_by_provider_ids(
        &self,
        provider_ids: &[String],
    ) -> Result<Vec<StoredProviderCatalogKeyStats>, DataLayerError> {
        self.inner
            .list_key_stats_by_provider_ids(provider_ids)
            .await
    }
}

fn provider(id: &str) -> StoredProviderCatalogProvider {
    let mut provider = StoredProviderCatalogProvider::new(
        id.to_string(),
        id.to_string(),
        None,
        "openai".to_string(),
    )
    .expect("provider should build");
    provider.config = Some(json!({ "pool_advanced": {} }));
    provider
}

fn key(id: &str, active: bool) -> StoredProviderCatalogKey {
    StoredProviderCatalogKey::new(
        id.to_string(),
        "provider-1".to_string(),
        id.to_string(),
        "oauth".to_string(),
        None,
        active,
    )
    .expect("key should build")
}

fn score_id(provider_id: &str, key_id: &str) -> String {
    let identity =
        PoolMemberIdentity::provider_api_key(provider_id.to_string(), key_id.to_string());
    crate::execution::serving::provider_key_pool_score_id(
        &identity,
        &crate::execution::serving::provider_key_pool_score_scope(),
    )
}

#[tokio::test]
async fn pool_score_rebuild_uses_maintenance_summaries_before_full_key_load() {
    let provider = provider("provider-1");
    let provider_catalog_repository = Arc::new(NoWideKeyProviderCatalogReadRepository::seed(
        vec![provider],
        Vec::new(),
        vec![
            key("key-a", true),
            key("key-b", true),
            key("key-disabled", false),
        ],
    ));
    let pool_score_repository = Arc::new(InMemoryPoolMemberScoreRepository::default());
    let data =
        GatewayDataState::with_provider_catalog_reader_for_tests(provider_catalog_repository)
            .with_pool_score_repository_for_tests(Arc::clone(&pool_score_repository));
    let state = AppState::new()
        .expect("gateway should build")
        .with_data_state_for_tests(data);

    let summary = perform_pool_score_rebuild_once_with_config(
        &state,
        PoolScoreRebuildWorkerConfig {
            interval: Duration::from_secs(60),
            max_upserts_per_tick: 1,
        },
    )
    .await
    .expect("rebuild should succeed");

    assert_eq!(
        summary,
        PoolScoreRebuildRunSummary {
            providers_checked: 1,
            providers_scored: 1,
            keys_seen: 2,
            scores_upserted: 1,
        }
    );

    let scores = state
        .data
        .get_pool_member_scores_by_ids(&GetPoolMemberScoresByIdsQuery {
            ids: vec![
                score_id("provider-1", "key-a"),
                score_id("provider-1", "key-b"),
            ],
        })
        .await
        .expect("scores should load");
    assert_eq!(scores.len(), 1);
    assert_eq!(scores[0].member_id, "key-a");
}
