use std::collections::{BTreeMap, BTreeSet};

use aether_data_runtime::repository::auth::{
    AuthApiKeyLookupKey, ResolvedAuthApiKeySnapshotReader,
};

use std::time::Duration;

use crate::data::auth::GatewayAuthApiKeySnapshot;
use crate::infrastructure::cache::AuthSnapshotCacheKey;
use crate::{AppState, GatewayError};

const AUTH_API_KEY_SNAPSHOT_RUNTIME_CACHE_TTL: Duration = Duration::from_secs(30);

use super::super::super::{AUTH_API_KEY_LAST_USED_MAX_ENTRIES, AUTH_API_KEY_LAST_USED_TTL};

impl AppState {
    pub(crate) async fn acquire_auth_snapshot_load_gate(
        &self,
    ) -> Result<Option<aether_runtime_base::ConcurrencyPermit>, GatewayError> {
        let Some(gate) = self.auth_snapshot_load_gate.as_ref() else {
            return Ok(None);
        };
        gate.acquire()
            .await
            .map(Some)
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn read_cached_auth_api_key_snapshot(
        &self,
        user_id: &str,
        api_key_id: &str,
        now_unix_secs: u64,
    ) -> Result<Option<GatewayAuthApiKeySnapshot>, GatewayError> {
        let cache_key = AuthSnapshotCacheKey::user_api_key_ids(user_id, api_key_id);
        if cache_key.is_empty() {
            return Ok(None);
        }
        self.auth_snapshot_cache
            .get_or_load(
                cache_key,
                AUTH_API_KEY_SNAPSHOT_RUNTIME_CACHE_TTL,
                || async move {
                    let _permit = self.acquire_auth_snapshot_load_gate().await?;
                    self.data
                        .read_auth_api_key_snapshot(user_id, api_key_id, now_unix_secs)
                        .await
                        .map_err(|err| GatewayError::Internal(err.to_string()))
                },
            )
            .await
    }

    pub(crate) async fn read_cached_auth_api_key_snapshot_by_key_hash(
        &self,
        key_hash: &str,
        now_unix_secs: u64,
    ) -> Result<Option<GatewayAuthApiKeySnapshot>, GatewayError> {
        let cache_key = AuthSnapshotCacheKey::key_hash(key_hash);
        if cache_key.is_empty() {
            return Ok(None);
        }
        let cache_generation = self.auth_snapshot_cache.generation();
        let snapshot = self
            .auth_snapshot_cache
            .get_or_load(
                cache_key.clone(),
                AUTH_API_KEY_SNAPSHOT_RUNTIME_CACHE_TTL,
                || async move {
                    let _permit = self.acquire_auth_snapshot_load_gate().await?;
                    self.data
                        .read_auth_api_key_snapshot_by_key_hash(key_hash, now_unix_secs)
                        .await
                        .map_err(|err| GatewayError::Internal(err.to_string()))
                },
            )
            .await?;
        if let Some(snapshot) = snapshot.as_ref() {
            self.auth_snapshot_cache.insert_if_generation(
                AuthSnapshotCacheKey::user_api_key_ids(&snapshot.user_id, &snapshot.api_key_id),
                Some(snapshot.clone()),
                AUTH_API_KEY_SNAPSHOT_RUNTIME_CACHE_TTL,
                cache_generation,
            );
        }
        Ok(snapshot)
    }

    pub(crate) async fn resolve_auth_api_key_snapshots_by_ids(
        &self,
        api_key_ids: &[String],
    ) -> Result<Vec<aether_data_runtime::repository::auth::StoredAuthApiKeySnapshot>, GatewayError>
    {
        if !self.has_auth_api_key_data_reader() {
            return Ok(Vec::new());
        }

        let api_key_ids = api_key_ids
            .iter()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        if api_key_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut snapshots = self
            .data
            .list_auth_api_key_snapshots_by_ids(&api_key_ids)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))?
            .into_iter()
            .map(|snapshot| (snapshot.api_key_id.clone(), snapshot))
            .collect::<BTreeMap<_, _>>();

        for api_key_id in &api_key_ids {
            if snapshots.contains_key(api_key_id) {
                continue;
            }
            let snapshot = self
                .data
                .find_stored_auth_api_key_snapshot(AuthApiKeyLookupKey::ApiKeyId(api_key_id))
                .await
                .map_err(|err| GatewayError::Internal(err.to_string()))?;
            if let Some(snapshot) = snapshot {
                snapshots.insert(api_key_id.clone(), snapshot);
            }
        }

        Ok(snapshots.into_values().collect())
    }

    pub(crate) async fn resolve_auth_api_key_names_by_ids(
        &self,
        api_key_ids: &[String],
    ) -> Result<BTreeMap<String, String>, GatewayError> {
        if !self.has_auth_api_key_data_reader() {
            return Ok(BTreeMap::new());
        }

        let api_key_ids = api_key_ids
            .iter()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        if api_key_ids.is_empty() {
            return Ok(BTreeMap::new());
        }

        let mut names = self
            .data
            .list_auth_api_key_snapshots_by_ids(&api_key_ids)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))?
            .into_iter()
            .filter_map(|snapshot| {
                snapshot
                    .api_key_name
                    .map(|name| (snapshot.api_key_id, name))
            })
            .collect::<BTreeMap<_, _>>();

        for api_key_id in &api_key_ids {
            if names.contains_key(api_key_id) {
                continue;
            }
            let snapshot = self
                .data
                .find_stored_auth_api_key_snapshot(AuthApiKeyLookupKey::ApiKeyId(api_key_id))
                .await
                .map_err(|err| GatewayError::Internal(err.to_string()))?;
            if let Some(name) = snapshot.and_then(|snapshot| snapshot.api_key_name) {
                names.insert(api_key_id.clone(), name);
            }
        }

        Ok(names)
    }

    pub(crate) async fn touch_auth_api_key_last_used_best_effort(&self, api_key_id: &str) {
        let api_key_id = api_key_id.trim();
        if api_key_id.is_empty() || !self.data.has_auth_api_key_writer() {
            return;
        }
        if !self.auth_api_key_last_used_cache.should_touch(
            api_key_id,
            AUTH_API_KEY_LAST_USED_TTL,
            AUTH_API_KEY_LAST_USED_MAX_ENTRIES,
        ) {
            return;
        }
        if let Err(err) = self.data.touch_auth_api_key_last_used(api_key_id).await {
            tracing::warn!(
                api_key_id = %api_key_id,
                error = ?err,
                "gateway auth api key last_used_at touch failed"
            );
        }
    }
}

#[cfg(test)]
mod tests;
