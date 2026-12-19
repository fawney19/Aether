use super::{
    GatewayDataState, StoredSystemConfigEntry, SystemConfigValueCacheState,
    SystemConfigValueInflightCompletion, SystemConfigValueInflightState,
};
use aether_data_runtime::DataLayerError;
use std::sync::Arc;
use std::time::Duration;

const SYSTEM_CONFIG_VALUE_CACHE_TTL: Duration = Duration::from_secs(30);
const SYSTEM_CONFIG_VALUE_CACHE_MAX_ENTRIES: usize = 512;
const SYSTEM_CONFIG_VALUE_CACHE_MAX_INFLIGHT: usize = 512;

enum SystemConfigValueLoadRegistration<'a> {
    Leader(SystemConfigValueLoadGuard<'a>),
    Follower(Arc<SystemConfigValueInflightState>),
    Saturated,
}

struct SystemConfigValueLoadGuard<'a> {
    cache: &'a SystemConfigValueCacheState,
    key: Option<String>,
    state: Arc<SystemConfigValueInflightState>,
    admission: Option<tokio::sync::OwnedSemaphorePermit>,
}

impl SystemConfigValueInflightState {
    async fn wait(&self) -> SystemConfigValueInflightCompletion {
        loop {
            if let Some(completion) = self.completion.get() {
                return completion.clone();
            }

            let mut notified = Box::pin(self.notify.notified());
            notified.as_mut().enable();
            if let Some(completion) = self.completion.get() {
                return completion.clone();
            }
            notified.await;
        }
    }
}

impl SystemConfigValueCacheState {
    fn get(&self, key: &str) -> Option<Option<serde_json::Value>> {
        self.entries.get_fresh(key, SYSTEM_CONFIG_VALUE_CACHE_TTL)
    }

    fn register(&self, key: &str) -> SystemConfigValueLoadRegistration<'_> {
        {
            let inflight = self
                .inflight
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(state) = inflight.get(key) {
                return SystemConfigValueLoadRegistration::Follower(Arc::clone(state));
            }
        }

        let _mutation = self
            .mutation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut inflight = self
            .inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(state) = inflight.get(key) {
            return SystemConfigValueLoadRegistration::Follower(Arc::clone(state));
        }
        if inflight.len() >= SYSTEM_CONFIG_VALUE_CACHE_MAX_INFLIGHT {
            return SystemConfigValueLoadRegistration::Saturated;
        }
        let Ok(admission) = Arc::clone(&self.admission).try_acquire_owned() else {
            return SystemConfigValueLoadRegistration::Saturated;
        };

        let state = Arc::new(SystemConfigValueInflightState {
            notify: Arc::new(tokio::sync::Notify::new()),
            completion: std::sync::OnceLock::new(),
        });
        inflight.insert(key.to_string(), Arc::clone(&state));
        SystemConfigValueLoadRegistration::Leader(SystemConfigValueLoadGuard {
            cache: self,
            key: Some(key.to_string()),
            state,
            admission: Some(admission),
        })
    }

    fn finish_loaded(
        &self,
        key: &str,
        state: &Arc<SystemConfigValueInflightState>,
        admission: tokio::sync::OwnedSemaphorePermit,
        value: Option<serde_json::Value>,
    ) {
        self.finish_current(
            key,
            state,
            admission,
            SystemConfigValueInflightCompletion::Loaded,
            Some(value),
        );
    }

    fn finish_current(
        &self,
        key: &str,
        state: &Arc<SystemConfigValueInflightState>,
        admission: tokio::sync::OwnedSemaphorePermit,
        completion: SystemConfigValueInflightCompletion,
        cache_value: Option<Option<serde_json::Value>>,
    ) {
        let _mutation = self
            .mutation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut inflight = self
            .inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        drop(admission);
        debug_assert!(self.admission.available_permits() > 0);
        if !inflight
            .get(key)
            .is_some_and(|current| Arc::ptr_eq(current, state))
        {
            return;
        }
        if let Some(value) = cache_value {
            self.entries.insert(
                key.to_string(),
                value,
                SYSTEM_CONFIG_VALUE_CACHE_TTL,
                SYSTEM_CONFIG_VALUE_CACHE_MAX_ENTRIES,
            );
        }
        let completed = state.completion.set(completion).is_ok();
        inflight.remove(key);
        drop(inflight);
        drop(_mutation);
        if completed {
            state.notify.notify_waiters();
        }
    }

    fn invalidate(&self, key: &str) {
        let _mutation = self
            .mutation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.entries.remove(key);
        let state = self
            .inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(key);
        let completed = state.as_ref().is_some_and(|state| {
            state
                .completion
                .set(SystemConfigValueInflightCompletion::Invalidated)
                .is_ok()
        });
        drop(_mutation);
        if completed {
            state
                .expect("completed state should exist")
                .notify
                .notify_waiters();
        }
    }

    fn clear(&self) {
        let _mutation = self
            .mutation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.entries.clear();
        let states = self
            .inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .drain()
            .map(|(_, state)| state)
            .collect::<Vec<_>>();
        let completed = states
            .iter()
            .filter(|state| {
                state
                    .completion
                    .set(SystemConfigValueInflightCompletion::Invalidated)
                    .is_ok()
            })
            .cloned()
            .collect::<Vec<_>>();
        drop(_mutation);
        for state in completed {
            state.notify.notify_waiters();
        }
    }
}

impl Default for SystemConfigValueCacheState {
    fn default() -> Self {
        Self {
            entries: aether_cache::ExpiringMap::default(),
            inflight: std::sync::Mutex::new(std::collections::HashMap::new()),
            mutation: std::sync::Mutex::new(()),
            admission: Arc::new(tokio::sync::Semaphore::new(
                SYSTEM_CONFIG_VALUE_CACHE_MAX_INFLIGHT,
            )),
        }
    }
}

impl SystemConfigValueLoadGuard<'_> {
    fn finish_loaded(&mut self, value: Option<serde_json::Value>) {
        if let Some(key) = self.key.take() {
            let admission = self
                .admission
                .take()
                .expect("active system config leader must own admission");
            self.cache
                .finish_loaded(&key, &self.state, admission, value);
        }
    }

    fn finish(&mut self, completion: SystemConfigValueInflightCompletion) {
        if let Some(key) = self.key.take() {
            let admission = self
                .admission
                .take()
                .expect("active system config leader must own admission");
            self.cache
                .finish_current(&key, &self.state, admission, completion, None);
        }
    }
}

impl Drop for SystemConfigValueLoadGuard<'_> {
    fn drop(&mut self) {
        self.finish(SystemConfigValueInflightCompletion::Cancelled);
    }
}

fn current_system_config_updated_at_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl GatewayDataState {
    pub(crate) async fn find_system_config_value(
        &self,
        key: &str,
    ) -> Result<Option<serde_json::Value>, DataLayerError> {
        if let Some(values) = &self.system_config_values {
            return Ok(values
                .read()
                .expect("system config values lock")
                .get(key)
                .map(|entry| entry.value.clone()));
        }
        if let Some(value) = self.system_config_value_cache.get(key) {
            return Ok(value);
        }

        loop {
            match self.system_config_value_cache.register(key) {
                SystemConfigValueLoadRegistration::Saturated => {
                    return Err(DataLayerError::TimedOut(format!(
                        "system config cache admission saturated for key '{key}'"
                    )));
                }
                SystemConfigValueLoadRegistration::Follower(state) => match state.wait().await {
                    SystemConfigValueInflightCompletion::Failed(error) => {
                        return Err(error);
                    }
                    SystemConfigValueInflightCompletion::Loaded => {
                        if let Some(value) = self.system_config_value_cache.get(key) {
                            return Ok(value);
                        }
                    }
                    SystemConfigValueInflightCompletion::Cancelled
                    | SystemConfigValueInflightCompletion::Invalidated => {}
                },
                SystemConfigValueLoadRegistration::Leader(mut guard) => {
                    if let Some(value) = self.system_config_value_cache.get(key) {
                        guard.finish(SystemConfigValueInflightCompletion::Loaded);
                        return Ok(value);
                    }
                    match self.load_system_config_value_uncached(key).await {
                        Ok(value) => {
                            guard.finish_loaded(value.clone());
                            return Ok(value);
                        }
                        Err(error) => {
                            guard
                                .finish(SystemConfigValueInflightCompletion::Failed(error.clone()));
                            return Err(error);
                        }
                    }
                }
            }
        }
    }

    async fn load_system_config_value_uncached(
        &self,
        key: &str,
    ) -> Result<Option<serde_json::Value>, DataLayerError> {
        let Some(backends) = self.backends.as_ref() else {
            return Ok(None);
        };
        crate::observability::request_diagnostics::observe_db_operation(
            "system_config_value",
            self.database_pool_summary(),
            backends.find_system_config_value(key),
        )
        .await
    }

    pub(crate) async fn find_system_config_value_strong(
        &self,
        key: &str,
    ) -> Result<Option<serde_json::Value>, DataLayerError> {
        if let Some(values) = &self.system_config_values {
            return Ok(values
                .read()
                .expect("system config values lock")
                .get(key)
                .map(|entry| entry.value.clone()));
        }
        let Some(backends) = self.backends.as_ref() else {
            return Ok(None);
        };
        crate::observability::request_diagnostics::observe_db_operation(
            "system_config_value_strong",
            self.database_pool_summary(),
            backends.find_system_config_value(key),
        )
        .await
    }

    pub(crate) async fn compare_and_set_system_config_string_value(
        &self,
        key: &str,
        expected: &str,
        replacement: &str,
    ) -> Result<bool, DataLayerError> {
        if let Some(values) = &self.system_config_values {
            let updated = {
                let mut values = values.write().expect("system config values lock");
                match values.get_mut(key) {
                    Some(entry) if entry.value.as_str() == Some(expected) => {
                        entry.value = serde_json::Value::String(replacement.to_string());
                        entry.updated_at_unix_secs =
                            Some(current_system_config_updated_at_unix_secs());
                        true
                    }
                    _ => false,
                }
            };
            self.clear_cached_system_config_value(key);
            return Ok(updated);
        }

        let result = match self.backends.as_ref() {
            Some(backends) => {
                crate::observability::request_diagnostics::observe_db_operation(
                    "system_config_compare_and_set",
                    self.database_pool_summary(),
                    backends.compare_and_set_system_config_string_value(key, expected, replacement),
                )
                .await
            }
            None => Ok(false),
        };
        self.clear_cached_system_config_value(key);
        result
    }

    pub(crate) async fn upsert_system_config_value(
        &self,
        key: &str,
        value: &serde_json::Value,
        description: Option<&str>,
    ) -> Result<serde_json::Value, DataLayerError> {
        Ok(self
            .upsert_system_config_entry(key, value, description)
            .await?
            .value)
    }

    pub(crate) async fn system_config_snapshot(
        &self,
        keys: &[&str],
    ) -> Result<serde_json::Map<String, serde_json::Value>, DataLayerError> {
        if let Some(values) = &self.system_config_values {
            let saved = values.read().expect("system config values lock");
            return Ok(keys
                .iter()
                .filter_map(|&key| saved.get(key).map(|e| (key.to_owned(), e.value.clone())))
                .collect());
        }
        match &self.backends {
            Some(backends) => backends.system_config_snapshot(keys).await,
            None => Ok(serde_json::Map::new()),
        }
    }

    pub(crate) async fn compare_and_upsert_system_configs(
        &self,
        expected: &serde_json::Map<String, serde_json::Value>,
        entries: &[StoredSystemConfigEntry],
    ) -> Result<bool, DataLayerError> {
        if let Some(values) = &self.system_config_values {
            let mut saved = values.write().expect("system config values lock");
            if entries
                .iter()
                .any(|entry| saved.get(&entry.key).map(|v| &v.value) != expected.get(&entry.key))
            {
                return Ok(false);
            }
            for mut entry in entries.iter().cloned() {
                entry.description = saved
                    .get(&entry.key)
                    .and_then(|old| old.description.clone())
                    .or(entry.description);
                entry.updated_at_unix_secs = Some(current_system_config_updated_at_unix_secs());
                saved.insert(entry.key.clone(), entry);
            }
        } else if let Some(backends) = &self.backends {
            if !backends
                .compare_and_upsert_system_configs(expected, entries)
                .await?
            {
                return Ok(false);
            }
        } else {
            return Err(DataLayerError::InvalidConfiguration(
                "system config storage unavailable".into(),
            ));
        }
        for entry in entries {
            self.clear_cached_system_config_value(&entry.key);
        }
        Ok(true)
    }

    pub(crate) async fn list_system_config_entries(
        &self,
    ) -> Result<Vec<StoredSystemConfigEntry>, DataLayerError> {
        if let Some(values) = &self.system_config_values {
            return Ok(values
                .read()
                .expect("system config values lock")
                .values()
                .cloned()
                .collect());
        }
        let Some(backends) = self.backends.as_ref() else {
            return Ok(Vec::new());
        };
        backends.list_system_config_entries().await
    }

    pub(crate) async fn upsert_system_config_entry(
        &self,
        key: &str,
        value: &serde_json::Value,
        description: Option<&str>,
    ) -> Result<StoredSystemConfigEntry, DataLayerError> {
        if let Some(values) = &self.system_config_values {
            let mut values = values.write().expect("system config values lock");
            let description = description
                .map(ToOwned::to_owned)
                .or_else(|| values.get(key).and_then(|entry| entry.description.clone()));
            let entry = StoredSystemConfigEntry {
                key: key.to_string(),
                value: value.clone(),
                description,
                updated_at_unix_secs: Some(current_system_config_updated_at_unix_secs()),
            };
            values.insert(key.to_string(), entry.clone());
            self.clear_cached_system_config_value(key);
            return Ok(entry);
        }
        if let Some(backends) = self.backends.as_ref() {
            if let Some(entry) = backends
                .upsert_system_config_entry(key, value, description)
                .await?
            {
                self.clear_cached_system_config_value(key);
                return Ok(entry);
            }
        }
        self.clear_cached_system_config_value(key);
        Ok(StoredSystemConfigEntry {
            key: key.to_string(),
            value: value.clone(),
            description: description.map(ToOwned::to_owned),
            updated_at_unix_secs: Some(current_system_config_updated_at_unix_secs()),
        })
    }

    pub(crate) async fn delete_system_config_value(
        &self,
        key: &str,
    ) -> Result<bool, DataLayerError> {
        if let Some(values) = &self.system_config_values {
            let deleted = values
                .write()
                .expect("system config values lock")
                .remove(key)
                .is_some();
            self.clear_cached_system_config_value(key);
            return Ok(deleted);
        }
        let Some(backends) = self.backends.as_ref() else {
            return Ok(false);
        };
        let deleted = backends.delete_system_config_value(key).await?;
        self.clear_cached_system_config_value(key);
        Ok(deleted)
    }

    fn clear_cached_system_config_value(&self, key: &str) {
        self.system_config_value_cache.invalidate(key);
    }

    pub(crate) async fn read_admin_system_stats(
        &self,
    ) -> Result<super::AdminSystemStats, DataLayerError> {
        match self.backends.as_ref() {
            Some(backends) => backends.read_admin_system_stats().await,
            None => Ok(super::AdminSystemStats::default()),
        }
    }

    pub(crate) async fn purge_admin_system_data(
        &self,
        target: aether_data_runtime::repository::system::AdminSystemPurgeTarget,
    ) -> Result<aether_data_runtime::repository::system::AdminSystemPurgeSummary, DataLayerError>
    {
        let purges_config = matches!(
            &target,
            aether_data_runtime::repository::system::AdminSystemPurgeTarget::Config
        );
        if purges_config {
            if let Some(values) = &self.system_config_values {
                let mut values = values.write().expect("system config values lock");
                let deleted = values.len() as u64;
                values.clear();
                self.system_config_value_cache.clear();
                let mut summary =
                    aether_data_runtime::repository::system::AdminSystemPurgeSummary::default();
                summary.add("system_configs", deleted);
                return Ok(summary);
            }
        }
        let result = match self.backends.as_ref() {
            Some(backends) => backends.purge_admin_system_data(target).await,
            None => Ok(aether_data_runtime::repository::system::AdminSystemPurgeSummary::default()),
        };
        if purges_config && result.is_ok() {
            self.system_config_value_cache.clear();
        }
        result
    }

    pub(crate) async fn export_admin_system_usage_aggregates(
        &self,
    ) -> Result<
        aether_data_runtime::repository::system::AdminSystemUsageAggregateSnapshot,
        DataLayerError,
    > {
        match self.backends.as_ref() {
            Some(backends) => backends.export_admin_system_usage_aggregates().await,
            None => Ok(
                aether_data_runtime::repository::system::AdminSystemUsageAggregateSnapshot::default(
                ),
            ),
        }
    }

    pub(crate) async fn import_admin_system_usage_aggregates(
        &self,
        snapshot: &aether_data_runtime::repository::system::AdminSystemUsageAggregateSnapshot,
        user_id_map: &std::collections::BTreeMap<String, String>,
        api_key_id_map: &std::collections::BTreeMap<String, String>,
        mode: aether_data_runtime::repository::system::AdminSystemUsageAggregateImportMode,
    ) -> Result<
        aether_data_runtime::repository::system::AdminSystemUsageAggregateImportSummary,
        DataLayerError,
    > {
        match self.backends.as_ref() {
            Some(backends) => {
                backends
                    .import_admin_system_usage_aggregates(
                        snapshot,
                        user_id_map,
                        api_key_id_map,
                        mode,
                    )
                    .await
            }
            None => Ok(
                aether_data_runtime::repository::system::AdminSystemUsageAggregateImportSummary::default(),
            ),
        }
    }

    pub(crate) async fn purge_admin_request_bodies_batch(
        &self,
        batch_size: usize,
    ) -> Result<aether_data_runtime::repository::system::AdminSystemPurgeSummary, DataLayerError>
    {
        match self.backends.as_ref() {
            Some(backends) => backends.purge_admin_request_bodies_batch(batch_size).await,
            None => Ok(aether_data_runtime::repository::system::AdminSystemPurgeSummary::default()),
        }
    }
}

#[cfg(test)]
mod tests;
