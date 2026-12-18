use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aether_cache::ExpiringMap;
use aether_data_contracts::repository::candidate_selection::{
    MinimalCandidateSelectionReadRepository, StoredApiFormatCandidateRowsQuery,
    StoredMinimalCandidateSelectionRow, StoredPoolKeyCandidateOrder,
    StoredPoolKeyCandidateRowsByKeyIdsQuery, StoredPoolKeyCandidateRowsQuery,
    StoredRequestedModelCandidateRowsQuery,
};
use aether_data_runtime::DataLayerError;
use async_trait::async_trait;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::time::timeout;
use tracing::warn;

const CANDIDATE_SELECTION_CACHE_TTL: Duration = Duration::from_secs(5);
const CANDIDATE_SELECTION_CACHE_MAX_ENTRIES: usize = 4096;
// New load-balance cursors normally have unique seeds. Limit their share of
// the page cache while retaining same-seed reuse and request coalescing.
const SEEDED_PAGE_CACHE_MAX_ENTRIES: usize = 64;
type PageCache = ExpiringMap<CandidateSelectionCacheKey, Vec<StoredMinimalCandidateSelectionRow>>;
const CANDIDATE_SELECTION_CACHE_MAX_INFLIGHT: usize = 4096;
// Database benchmarks run inside the test binary. Keep the same deadlines
// there and advance Tokio's clock in tests that exercise timeouts.
const CANDIDATE_SELECTION_CACHE_LOAD_TIMEOUT: Duration = Duration::from_secs(10);
const CANDIDATE_SELECTION_CACHE_INFLIGHT_WAIT_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) struct CachedMinimalCandidateSelectionReadRepository {
    inner: Arc<dyn MinimalCandidateSelectionReadRepository>,
    entries: PageCache,
    seeded_pages: PageCache,
    inflight: Mutex<HashMap<CandidateSelectionCacheKey, Arc<InflightState>>>,
    epoch: AtomicU64,
    mutation: Mutex<()>,
    admission: Arc<Semaphore>,
}

impl CachedMinimalCandidateSelectionReadRepository {
    pub(super) fn new(inner: Arc<dyn MinimalCandidateSelectionReadRepository>) -> Self {
        Self {
            inner,
            entries: ExpiringMap::new(),
            seeded_pages: ExpiringMap::new(),
            inflight: Mutex::new(HashMap::new()),
            epoch: AtomicU64::new(0),
            mutation: Mutex::new(()),
            admission: Arc::new(Semaphore::new(CANDIDATE_SELECTION_CACHE_MAX_INFLIGHT)),
        }
    }

    fn page_cache(&self, key: &CandidateSelectionCacheKey) -> (&PageCache, usize) {
        if matches!(
            key,
            CandidateSelectionCacheKey::PoolKeyRowsForGroup {
                order: StoredPoolKeyCandidateOrder::LoadBalance { .. }
                    | StoredPoolKeyCandidateOrder::LoadBalanceAfter { .. },
                ..
            }
        ) {
            (&self.seeded_pages, SEEDED_PAGE_CACHE_MAX_ENTRIES)
        } else {
            (
                &self.entries,
                CANDIDATE_SELECTION_CACHE_MAX_ENTRIES - SEEDED_PAGE_CACHE_MAX_ENTRIES,
            )
        }
    }

    fn cached_rows(
        &self,
        key: &CandidateSelectionCacheKey,
    ) -> Option<Vec<StoredMinimalCandidateSelectionRow>> {
        self.page_cache(key)
            .0
            .get_fresh(key, CANDIDATE_SELECTION_CACHE_TTL)
    }

    async fn get_or_load<F, Fut>(
        &self,
        key: CandidateSelectionCacheKey,
        load: F,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError>
    where
        F: Fn() -> Fut,
        Fut: Future<Output = Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError>>,
    {
        if let Some(rows) = self.cached_rows(&key) {
            return Ok(rows);
        }

        self.load_after_cache_miss(key, load).await
    }

    async fn load_after_cache_miss<F, Fut>(
        &self,
        key: CandidateSelectionCacheKey,
        load: F,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError>
    where
        F: Fn() -> Fut,
        Fut: Future<Output = Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError>>,
    {
        loop {
            match self.register_inflight(&key) {
                InflightRegistration::Saturated => {
                    return Err(DataLayerError::TimedOut(format!(
                        "candidate selection cache admission saturated for {key:?}"
                    )));
                }
                InflightRegistration::Follower(state) => {
                    match timeout(
                        CANDIDATE_SELECTION_CACHE_INFLIGHT_WAIT_TIMEOUT,
                        state.wait(),
                    )
                    .await
                    {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => return Err(error),
                        Err(_) => self.expire_inflight(&key, &state),
                    }
                    if let Some(rows) = self.cached_rows(&key) {
                        return Ok(rows);
                    }
                    continue;
                }
                InflightRegistration::Leader(mut guard) => {
                    // A writer may have populated the cache after the first
                    // miss but before this flight was registered.
                    if let Some(rows) = self.cached_rows(&key) {
                        return Ok(rows);
                    }

                    let result = load_candidate_selection_rows_with_timeout(&key, load()).await;
                    match &result {
                        Ok(rows) => guard.finish_loaded(rows.clone()),
                        Err(error) => guard.finish(Some(error.clone())),
                    }
                    return result;
                }
            }
        }
    }

    fn register_inflight(&self, key: &CandidateSelectionCacheKey) -> InflightRegistration<'_> {
        let mut inflight = self
            .inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(state) = inflight.get(key) {
            return InflightRegistration::Follower(Arc::clone(state));
        }
        if inflight.len() >= CANDIDATE_SELECTION_CACHE_MAX_INFLIGHT {
            return InflightRegistration::Saturated;
        }
        let Ok(admission) = Arc::clone(&self.admission).try_acquire_owned() else {
            return InflightRegistration::Saturated;
        };
        let state = Arc::new(InflightState {
            epoch: self.epoch.load(Ordering::Acquire),
            notify: Notify::new(),
            completed: AtomicBool::new(false),
            error: Mutex::new(None),
        });
        inflight.insert(key.clone(), Arc::clone(&state));
        InflightRegistration::Leader(InflightGuard::new(self, key.clone(), state, admission))
    }

    fn finish_inflight(
        &self,
        key: &CandidateSelectionCacheKey,
        state: &Arc<InflightState>,
        rows: Option<Vec<StoredMinimalCandidateSelectionRow>>,
        admission: Option<OwnedSemaphorePermit>,
    ) -> Option<Arc<InflightState>> {
        let _mutation = self
            .mutation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut inflight = self
            .inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        drop(admission);
        if !inflight
            .get(key)
            .is_some_and(|current| Arc::ptr_eq(current, state))
            || self.epoch.load(Ordering::Acquire) != state.epoch
        {
            return None;
        }
        if let Some(rows) = rows {
            let (cache, limit) = self.page_cache(key);
            cache.insert(key.clone(), rows, CANDIDATE_SELECTION_CACHE_TTL, limit);
        }
        let removed = inflight.remove(key);
        drop(inflight);
        drop(_mutation);
        removed
    }

    fn expire_inflight(&self, key: &CandidateSelectionCacheKey, state: &Arc<InflightState>) {
        let _mutation = self
            .mutation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let removed = {
            let mut inflight = self
                .inflight
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if inflight
                .get(key)
                .is_some_and(|current| Arc::ptr_eq(current, state))
            {
                inflight.remove(key)
            } else {
                None
            }
        };
        drop(_mutation);
        if let Some(state) = removed {
            warn!(
                event_name = "candidate_selection_cache_inflight_expired",
                log_type = "ops",
                cache_key = ?key,
                wait_timeout_ms = CANDIDATE_SELECTION_CACHE_INFLIGHT_WAIT_TIMEOUT.as_millis() as u64,
                "gateway candidate selection cache expired stale inflight load"
            );
            state.complete(None);
        }
    }

    fn clear(&self) {
        let _mutation = self
            .mutation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.entries.clear();
        self.seeded_pages.clear();
        let states = self
            .inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .drain()
            .map(|(_, state)| state)
            .collect::<Vec<_>>();
        if !states.is_empty() {
            warn!(
                event_name = "candidate_selection_cache_inflight_cleared",
                log_type = "ops",
                "gateway candidate selection cache cleared in-flight loads"
            );
            for state in states {
                state.complete(None);
            }
        }
    }
}

struct InflightState {
    epoch: u64,
    notify: Notify,
    completed: AtomicBool,
    error: Mutex<Option<DataLayerError>>,
}

impl InflightState {
    fn complete(&self, error: Option<DataLayerError>) {
        if let Some(error) = error {
            if let Ok(mut current) = self.error.lock() {
                *current = Some(error);
            }
        }
        if !self.completed.swap(true, Ordering::AcqRel) {
            self.notify.notify_waiters();
        }
    }

    async fn wait(&self) -> Result<(), DataLayerError> {
        loop {
            if self.completed.load(Ordering::Acquire) {
                return self
                    .error
                    .lock()
                    .ok()
                    .and_then(|error| error.clone())
                    .map_or(Ok(()), Err);
            }

            // Register before checking completion a second time. Creating a
            // Notified future alone is insufficient because notify_waiters()
            // can otherwise run before the future's first poll.
            let mut notified = Box::pin(self.notify.notified());
            notified.as_mut().enable();
            if self.completed.load(Ordering::Acquire) {
                return self
                    .error
                    .lock()
                    .ok()
                    .and_then(|error| error.clone())
                    .map_or(Ok(()), Err);
            }
            notified.await;
        }
    }
}

enum InflightRegistration<'a> {
    Leader(InflightGuard<'a>),
    Follower(Arc<InflightState>),
    Saturated,
}

struct InflightGuard<'a> {
    cache: &'a CachedMinimalCandidateSelectionReadRepository,
    key: Option<CandidateSelectionCacheKey>,
    state: Arc<InflightState>,
    admission: Option<OwnedSemaphorePermit>,
}

impl<'a> InflightGuard<'a> {
    fn new(
        cache: &'a CachedMinimalCandidateSelectionReadRepository,
        key: CandidateSelectionCacheKey,
        state: Arc<InflightState>,
        admission: OwnedSemaphorePermit,
    ) -> Self {
        Self {
            cache,
            key: Some(key),
            state,
            admission: Some(admission),
        }
    }

    fn epoch(&self) -> u64 {
        self.state.epoch
    }

    fn finish_loaded(&mut self, rows: Vec<StoredMinimalCandidateSelectionRow>) {
        let removed = self.key.take().and_then(|key| {
            self.cache
                .finish_inflight(&key, &self.state, Some(rows), self.admission.take())
        });
        self.admission.take();
        if let Some(removed) = removed {
            removed.complete(None);
        }
    }

    fn finish(&mut self, error: Option<DataLayerError>) {
        let removed = self.key.take().and_then(|key| {
            self.cache
                .finish_inflight(&key, &self.state, None, self.admission.take())
        });
        self.admission.take();
        if let Some(removed) = removed {
            removed.complete(error);
        }
    }
}

impl Drop for InflightGuard<'_> {
    fn drop(&mut self) {
        self.finish(None);
    }
}

async fn load_candidate_selection_rows_with_timeout<Fut>(
    key: &CandidateSelectionCacheKey,
    load: Fut,
) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError>
where
    Fut: Future<Output = Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError>>,
{
    match timeout(CANDIDATE_SELECTION_CACHE_LOAD_TIMEOUT, load).await {
        Ok(result) => result,
        Err(_) => {
            warn!(
                event_name = "candidate_selection_cache_load_timeout",
                log_type = "ops",
                cache_key = ?key,
                timeout_ms = CANDIDATE_SELECTION_CACHE_LOAD_TIMEOUT.as_millis() as u64,
                "gateway candidate selection cache load timed out"
            );
            Err(DataLayerError::TimedOut(format!(
                "candidate selection cache load exceeded {}ms for {key:?}",
                CANDIDATE_SELECTION_CACHE_LOAD_TIMEOUT.as_millis()
            )))
        }
    }
}

#[async_trait]
impl MinimalCandidateSelectionReadRepository for CachedMinimalCandidateSelectionReadRepository {
    fn clear_local_cache(&self) {
        self.clear();
        self.inner.clear_local_cache();
    }

    async fn list_for_exact_api_format(
        &self,
        api_format: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        let key = CandidateSelectionCacheKey::ApiFormat {
            api_format: normalize_api_format_key(api_format),
        };
        self.get_or_load(key, || self.inner.list_for_exact_api_format(api_format))
            .await
    }

    async fn list_for_exact_api_format_page(
        &self,
        query: &StoredApiFormatCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        let key = CandidateSelectionCacheKey::ApiFormatPage {
            api_format: normalize_api_format_key(&query.api_format),
            offset: query.offset,
            limit: query.limit,
        };
        self.get_or_load(key, || self.inner.list_for_exact_api_format_page(query))
            .await
    }

    async fn list_for_exact_api_format_and_global_model(
        &self,
        api_format: &str,
        global_model_name: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        let key = CandidateSelectionCacheKey::ApiFormatAndGlobalModel {
            api_format: normalize_api_format_key(api_format),
            global_model_name: global_model_name.to_string(),
        };
        self.get_or_load(key, || {
            self.inner
                .list_for_exact_api_format_and_global_model(api_format, global_model_name)
        })
        .await
    }

    async fn list_for_exact_api_format_and_requested_model(
        &self,
        api_format: &str,
        requested_model_name: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        let key = CandidateSelectionCacheKey::ApiFormatAndRequestedModel {
            api_format: normalize_api_format_key(api_format),
            requested_model_name: requested_model_name.to_string(),
        };
        self.get_or_load(key, || {
            self.inner
                .list_for_exact_api_format_and_requested_model(api_format, requested_model_name)
        })
        .await
    }

    async fn list_for_exact_api_format_and_requested_model_page(
        &self,
        query: &StoredRequestedModelCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        let key = CandidateSelectionCacheKey::RequestedModelPage {
            api_format: normalize_api_format_key(&query.api_format),
            requested_model_name: query.requested_model_name.clone(),
            offset: query.offset,
            limit: query.limit,
        };
        self.get_or_load(key, || {
            self.inner
                .list_for_exact_api_format_and_requested_model_page(query)
        })
        .await
    }

    async fn list_pool_key_rows_for_group(
        &self,
        query: &StoredPoolKeyCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        let key = CandidateSelectionCacheKey::PoolKeyRowsForGroup {
            api_format: normalize_api_format_key(&query.api_format),
            provider_id: query.provider_id.clone(),
            endpoint_id: query.endpoint_id.clone(),
            model_id: query.model_id.clone(),
            selected_provider_model_name: query.selected_provider_model_name.clone(),
            order: query.order.clone(),
            offset: query.offset,
            limit: query.limit,
        };
        self.get_or_load(key, || self.inner.list_pool_key_rows_for_group(query))
            .await
    }

    async fn list_pool_key_rows_for_group_key_ids(
        &self,
        query: &StoredPoolKeyCandidateRowsByKeyIdsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        let key = CandidateSelectionCacheKey::PoolKeyRowsForGroupKeyIds {
            api_format: normalize_api_format_key(&query.api_format),
            provider_id: query.provider_id.clone(),
            endpoint_id: query.endpoint_id.clone(),
            model_id: query.model_id.clone(),
            selected_provider_model_name: query.selected_provider_model_name.clone(),
            key_ids: query.key_ids.clone(),
        };
        self.get_or_load(key, || {
            self.inner.list_pool_key_rows_for_group_key_ids(query)
        })
        .await
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum CandidateSelectionCacheKey {
    ApiFormat {
        api_format: String,
    },
    ApiFormatPage {
        api_format: String,
        offset: u32,
        limit: u32,
    },
    ApiFormatAndGlobalModel {
        api_format: String,
        global_model_name: String,
    },
    ApiFormatAndRequestedModel {
        api_format: String,
        requested_model_name: String,
    },
    RequestedModelPage {
        api_format: String,
        requested_model_name: String,
        offset: u32,
        limit: u32,
    },
    PoolKeyRowsForGroup {
        api_format: String,
        provider_id: String,
        endpoint_id: String,
        model_id: String,
        selected_provider_model_name: String,
        order: StoredPoolKeyCandidateOrder,
        offset: u32,
        limit: u32,
    },
    PoolKeyRowsForGroupKeyIds {
        api_format: String,
        provider_id: String,
        endpoint_id: String,
        model_id: String,
        selected_provider_model_name: String,
        key_ids: Vec<String>,
    },
}

fn normalize_api_format_key(api_format: &str) -> String {
    crate::execution::serving::normalize_api_format_alias(api_format.trim())
}

#[cfg(test)]
mod tests;
