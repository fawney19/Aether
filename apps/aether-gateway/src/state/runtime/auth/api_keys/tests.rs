use std::collections::BTreeMap;
use std::sync::Arc;

use aether_data_runtime::repository::auth::{
    AuthApiKeyExportSummary, AuthApiKeyLookupKey, AuthApiKeyReadRepository,
    InMemoryAuthApiKeySnapshotRepository, StandaloneApiKeyExportListQuery,
    StoredAuthApiKeyExportRecord, StoredAuthApiKeySnapshot,
};
use async_trait::async_trait;

use crate::AppState;

#[derive(Debug)]
struct PartialListAuthApiKeyRepository {
    lookup: InMemoryAuthApiKeySnapshotRepository,
}

#[async_trait]
impl AuthApiKeyReadRepository for PartialListAuthApiKeyRepository {
    async fn find_api_key_snapshot(
        &self,
        key: AuthApiKeyLookupKey<'_>,
    ) -> Result<Option<StoredAuthApiKeySnapshot>, aether_data_runtime::DataLayerError> {
        self.lookup.find_api_key_snapshot(key).await
    }

    async fn list_api_key_snapshots_by_ids(
        &self,
        _api_key_ids: &[String],
    ) -> Result<Vec<StoredAuthApiKeySnapshot>, aether_data_runtime::DataLayerError> {
        Ok(Vec::new())
    }

    async fn list_export_api_keys_by_user_ids(
        &self,
        user_ids: &[String],
    ) -> Result<Vec<StoredAuthApiKeyExportRecord>, aether_data_runtime::DataLayerError> {
        self.lookup.list_export_api_keys_by_user_ids(user_ids).await
    }

    async fn list_export_api_keys_by_ids(
        &self,
        api_key_ids: &[String],
    ) -> Result<Vec<StoredAuthApiKeyExportRecord>, aether_data_runtime::DataLayerError> {
        self.lookup.list_export_api_keys_by_ids(api_key_ids).await
    }

    async fn list_export_api_keys_by_name_search(
        &self,
        name_search: &str,
    ) -> Result<Vec<StoredAuthApiKeyExportRecord>, aether_data_runtime::DataLayerError> {
        self.lookup
            .list_export_api_keys_by_name_search(name_search)
            .await
    }

    async fn list_export_standalone_api_keys_page(
        &self,
        query: &StandaloneApiKeyExportListQuery,
    ) -> Result<Vec<StoredAuthApiKeyExportRecord>, aether_data_runtime::DataLayerError> {
        self.lookup
            .list_export_standalone_api_keys_page(query)
            .await
    }

    async fn count_export_standalone_api_keys(
        &self,
        is_active: Option<bool>,
    ) -> Result<u64, aether_data_runtime::DataLayerError> {
        self.lookup
            .count_export_standalone_api_keys(is_active)
            .await
    }

    async fn summarize_export_api_keys_by_user_ids(
        &self,
        user_ids: &[String],
        now_unix_secs: u64,
    ) -> Result<AuthApiKeyExportSummary, aether_data_runtime::DataLayerError> {
        self.lookup
            .summarize_export_api_keys_by_user_ids(user_ids, now_unix_secs)
            .await
    }

    async fn summarize_export_non_standalone_api_keys(
        &self,
        now_unix_secs: u64,
    ) -> Result<AuthApiKeyExportSummary, aether_data_runtime::DataLayerError> {
        self.lookup
            .summarize_export_non_standalone_api_keys(now_unix_secs)
            .await
    }

    async fn summarize_export_standalone_api_keys(
        &self,
        now_unix_secs: u64,
    ) -> Result<AuthApiKeyExportSummary, aether_data_runtime::DataLayerError> {
        self.lookup
            .summarize_export_standalone_api_keys(now_unix_secs)
            .await
    }

    async fn find_export_standalone_api_key_by_id(
        &self,
        api_key_id: &str,
    ) -> Result<Option<StoredAuthApiKeyExportRecord>, aether_data_runtime::DataLayerError> {
        self.lookup
            .find_export_standalone_api_key_by_id(api_key_id)
            .await
    }

    async fn list_export_standalone_api_keys(
        &self,
    ) -> Result<Vec<StoredAuthApiKeyExportRecord>, aether_data_runtime::DataLayerError> {
        self.lookup.list_export_standalone_api_keys().await
    }
}

fn sample_usage_auth_snapshot(
    api_key_id: &str,
    user_id: &str,
    api_key_name: &str,
) -> StoredAuthApiKeySnapshot {
    StoredAuthApiKeySnapshot::new(
        user_id.to_string(),
        "alice".to_string(),
        Some("alice@example.com".to_string()),
        "user".to_string(),
        "local".to_string(),
        true,
        false,
        None,
        None,
        None,
        api_key_id.to_string(),
        Some(api_key_name.to_string()),
        true,
        false,
        false,
        Some(60),
        Some(5),
        None,
        None,
        None,
        None,
    )
    .expect("auth api key snapshot should build")
}

#[tokio::test]
async fn resolve_auth_api_key_names_by_ids_falls_back_to_single_lookup_for_missing_list_rows() {
    let repository = Arc::new(PartialListAuthApiKeyRepository {
        lookup: InMemoryAuthApiKeySnapshotRepository::seed(vec![(
            None,
            sample_usage_auth_snapshot("key-1", "user-1", "fresh-default"),
        )]),
    });
    let state = AppState::new()
        .expect("state should build")
        .with_auth_api_key_data_reader_for_tests(repository);

    let names = state
        .resolve_auth_api_key_names_by_ids(&["key-1".to_string()])
        .await
        .expect("api key name resolution should succeed");

    assert_eq!(
        names,
        BTreeMap::from([("key-1".to_string(), "fresh-default".to_string())])
    );
}

#[tokio::test]
async fn resolve_auth_api_key_snapshots_by_ids_falls_back_to_single_lookup_for_missing_list_rows() {
    let repository = Arc::new(PartialListAuthApiKeyRepository {
        lookup: InMemoryAuthApiKeySnapshotRepository::seed(vec![(
            None,
            sample_usage_auth_snapshot("key-1", "user-1", "fresh-default"),
        )]),
    });
    let state = AppState::new()
        .expect("state should build")
        .with_auth_api_key_data_reader_for_tests(repository);

    let snapshots = state
        .resolve_auth_api_key_snapshots_by_ids(&["key-1".to_string()])
        .await
        .expect("api key snapshot resolution should succeed");

    assert_eq!(snapshots.len(), 1);
    assert_eq!(snapshots[0].api_key_id, "key-1");
    assert_eq!(snapshots[0].api_key_name.as_deref(), Some("fresh-default"));
}
