use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use aether_cache::ExpiringMap;
use aether_data_contracts::repository::routing_profiles::{
    RoutingGroupBindingQuery, RoutingGroupBindingSubject, RoutingGroupLookupKey,
    RoutingGroupReadRepository, StoredRoutingGroup, StoredRoutingGroupBinding,
    StoredRoutingGroupVersion,
};
use aether_data_runtime::DataLayerError;
use async_trait::async_trait;
use tokio::sync::Notify;

// Routing profile writes clear this local cache. Keep the fallback TTL bounded
// so a missed cross-node invalidation cannot route traffic stale for minutes.
const ROUTING_GROUP_CACHE_STALE_TTL: Duration = Duration::from_secs(60);
const ROUTING_GROUP_CACHE_MAX_ENTRIES: usize = 4_096;
const ROUTING_GROUP_CACHE_MAX_INFLIGHT: usize = 4_096;
const ROUTING_GROUP_CACHE_LOAD_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) struct CachedRoutingGroupReadRepository {
    inner: Arc<dyn RoutingGroupReadRepository>,
    entries: ExpiringMap<RoutingGroupCacheKey, RoutingGroupCacheValue>,
    inflight: Mutex<HashMap<RoutingGroupCacheKey, Arc<RoutingGroupInflightState>>>,
    admission: Arc<tokio::sync::Semaphore>,
    generation: AtomicU64,
    mutation: Mutex<()>,
}

impl CachedRoutingGroupReadRepository {
    pub(super) fn new(inner: Arc<dyn RoutingGroupReadRepository>) -> Self {
        Self {
            inner,
            entries: ExpiringMap::new(),
            inflight: Mutex::new(HashMap::new()),
            admission: Arc::new(tokio::sync::Semaphore::new(
                ROUTING_GROUP_CACHE_MAX_INFLIGHT,
            )),
            generation: AtomicU64::new(0),
            mutation: Mutex::new(()),
        }
    }

    fn clear(&self) {
        let _mutation = self
            .mutation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.entries.clear();
        let states = self
            .inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .drain()
            .map(|(_, state)| {
                let _ = state
                    .completion
                    .set(RoutingGroupInflightCompletion::Invalidated);
                state
            })
            .collect::<Vec<_>>();
        drop(_mutation);
        for state in states {
            state.notify.notify_waiters();
        }
    }

    async fn get_or_load<F, Fut>(
        &self,
        key: RoutingGroupCacheKey,
        mut load: F,
    ) -> Result<RoutingGroupCacheValue, DataLayerError>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<RoutingGroupCacheValue, DataLayerError>>,
    {
        loop {
            if let Some(value) = self.cached_value(&key) {
                return Ok(value);
            }

            match self.register_inflight(&key) {
                RoutingGroupInflightRegistration::Saturated => {
                    return Err(DataLayerError::TimedOut(format!(
                        "routing group cache admission saturated for {key:?}"
                    )));
                }
                RoutingGroupInflightRegistration::Leader(mut guard) => {
                    // A previous leader can publish between the optimistic
                    // cache read and this registration.
                    if let Some(value) = self.cached_value(&key) {
                        guard.finish(RoutingGroupInflightCompletion::Loaded(value.clone()));
                        return Ok(value);
                    }

                    let result = match tokio::time::timeout(
                        ROUTING_GROUP_CACHE_LOAD_TIMEOUT,
                        load(),
                    )
                    .await
                    {
                        Ok(result) => result,
                        Err(_) => Err(DataLayerError::TimedOut(format!(
                            "routing group cache load exceeded {}ms for {key:?}",
                            ROUTING_GROUP_CACHE_LOAD_TIMEOUT.as_millis()
                        ))),
                    };
                    match result {
                        Ok(value) => {
                            self.insert_if_generation(key.clone(), value.clone(), guard.generation);
                            guard.finish(RoutingGroupInflightCompletion::Loaded(value.clone()));
                            return Ok(value);
                        }
                        Err(error) => {
                            guard.finish(RoutingGroupInflightCompletion::Failed(
                                SharedDataLayerError::from(&error),
                            ));
                            return Err(error);
                        }
                    }
                }
                RoutingGroupInflightRegistration::Follower(state) => {
                    state.wait().await;
                    match self.follower_completion(&state) {
                        Some(RoutingGroupInflightCompletion::Loaded(value)) => return Ok(value),
                        Some(RoutingGroupInflightCompletion::Failed(error)) => {
                            return Err(error.into_data_layer_error());
                        }
                        Some(
                            RoutingGroupInflightCompletion::Cancelled
                            | RoutingGroupInflightCompletion::Invalidated,
                        )
                        | None => continue,
                    }
                }
            }
        }
    }

    fn cached_value(&self, key: &RoutingGroupCacheKey) -> Option<RoutingGroupCacheValue> {
        self.entries
            .get_with_age(key, ROUTING_GROUP_CACHE_STALE_TTL)
            .map(|(value, _age)| value)
    }

    fn follower_completion(
        &self,
        state: &RoutingGroupInflightState,
    ) -> Option<RoutingGroupInflightCompletion> {
        // Double-check the generation around the completion read. This keeps
        // the hot follower path lock-free while ensuring clear() cannot race
        // between an old-generation check and returning a loaded value.
        let before = self.generation.load(Ordering::Acquire);
        let completion = state.completion.get().cloned();
        let after = self.generation.load(Ordering::Acquire);
        (before == state.generation && before == after)
            .then_some(completion)
            .flatten()
    }

    fn insert_if_generation(
        &self,
        key: RoutingGroupCacheKey,
        value: RoutingGroupCacheValue,
        generation: u64,
    ) {
        let _mutation = self
            .mutation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.generation.load(Ordering::Acquire) != generation {
            return;
        }
        self.entries.insert(
            key,
            value,
            ROUTING_GROUP_CACHE_STALE_TTL,
            ROUTING_GROUP_CACHE_MAX_ENTRIES,
        );
    }

    fn register_inflight(
        &self,
        key: &RoutingGroupCacheKey,
    ) -> RoutingGroupInflightRegistration<'_> {
        // Existing followers only touch the per-key map. Avoid taking the
        // mutation lock on the 20k-request hot path; that lock is reserved
        // for leader insertion and invalidation ordering.
        {
            let inflight = self
                .inflight
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(state) = inflight.get(key) {
                return RoutingGroupInflightRegistration::Follower(Arc::clone(state));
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
            return RoutingGroupInflightRegistration::Follower(Arc::clone(state));
        }
        if inflight.len() >= ROUTING_GROUP_CACHE_MAX_INFLIGHT {
            return RoutingGroupInflightRegistration::Saturated;
        }
        let Ok(admission) = Arc::clone(&self.admission).try_acquire_owned() else {
            return RoutingGroupInflightRegistration::Saturated;
        };

        let state = Arc::new(RoutingGroupInflightState {
            notify: Arc::new(Notify::new()),
            completion: OnceLock::new(),
            generation: self.generation.load(Ordering::Acquire),
        });
        let generation = state.generation;
        inflight.insert(key.clone(), Arc::clone(&state));
        RoutingGroupInflightRegistration::Leader(RoutingGroupInflightGuard {
            cache: self,
            key: Some(key.clone()),
            state,
            generation,
            admission: Some(admission),
        })
    }

    fn finish_inflight(
        &self,
        key: &RoutingGroupCacheKey,
        state: &Arc<RoutingGroupInflightState>,
        admission: tokio::sync::OwnedSemaphorePermit,
        completion: RoutingGroupInflightCompletion,
    ) {
        let _mutation = self
            .mutation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let removed = {
            let mut inflight = self
                .inflight
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            drop(admission);
            debug_assert!(self.admission.available_permits() > 0);
            if inflight
                .get(key)
                .is_some_and(|current| Arc::ptr_eq(current, state))
            {
                let _ = state.completion.set(completion);
                inflight.remove(key);
                true
            } else {
                false
            }
        };
        drop(_mutation);
        if removed {
            state.notify.notify_waiters();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum RoutingGroupCacheKey {
    ListGroups,
    HasAnyBinding,
    FindById(String),
    FindByName(String),
    FindSystemDefault,
    Bindings {
        group_id: Option<String>,
        subject_type: Option<&'static str>,
        subject_id: Option<String>,
    },
    Versions(String),
}

#[derive(Debug, Clone)]
enum RoutingGroupCacheValue {
    Groups(Vec<StoredRoutingGroup>),
    Bool(bool),
    Group(Option<StoredRoutingGroup>),
    Bindings(Vec<StoredRoutingGroupBinding>),
    Versions(Vec<StoredRoutingGroupVersion>),
}

struct RoutingGroupInflightState {
    notify: Arc<Notify>,
    completion: OnceLock<RoutingGroupInflightCompletion>,
    generation: u64,
}

impl RoutingGroupInflightState {
    async fn wait(&self) {
        loop {
            if self.completion.get().is_some() {
                return;
            }

            // Register before checking completion a second time. This closes
            // the completion/notify race even if the follower is not polled
            // until after the leader has broadcast with notify_waiters().
            let mut notified = Box::pin(self.notify.notified());
            notified.as_mut().enable();
            if self.completion.get().is_some() {
                return;
            }
            notified.await;
        }
    }
}

#[derive(Clone)]
enum RoutingGroupInflightCompletion {
    Loaded(RoutingGroupCacheValue),
    Failed(SharedDataLayerError),
    Cancelled,
    Invalidated,
}

enum RoutingGroupInflightRegistration<'a> {
    Leader(RoutingGroupInflightGuard<'a>),
    Follower(Arc<RoutingGroupInflightState>),
    Saturated,
}

struct RoutingGroupInflightGuard<'a> {
    cache: &'a CachedRoutingGroupReadRepository,
    key: Option<RoutingGroupCacheKey>,
    state: Arc<RoutingGroupInflightState>,
    generation: u64,
    admission: Option<tokio::sync::OwnedSemaphorePermit>,
}

impl RoutingGroupInflightGuard<'_> {
    fn finish(&mut self, completion: RoutingGroupInflightCompletion) {
        if let Some(key) = self.key.take() {
            let admission = self
                .admission
                .take()
                .expect("active routing group leader must own admission");
            self.cache
                .finish_inflight(&key, &self.state, admission, completion);
        }
    }
}

impl Drop for RoutingGroupInflightGuard<'_> {
    fn drop(&mut self) {
        self.finish(RoutingGroupInflightCompletion::Cancelled);
    }
}

#[derive(Clone)]
enum SharedDataLayerError {
    InvalidConfiguration(String),
    InvalidInput(String),
    Postgres(String),
    Redis(String),
    Sql(String),
    TimedOut(String),
    UnexpectedValue(String),
}

impl From<&DataLayerError> for SharedDataLayerError {
    fn from(error: &DataLayerError) -> Self {
        match error {
            DataLayerError::InvalidConfiguration(message) => {
                Self::InvalidConfiguration(message.clone())
            }
            DataLayerError::InvalidInput(message) => Self::InvalidInput(message.clone()),
            DataLayerError::Postgres(message) => Self::Postgres(message.clone()),
            DataLayerError::Redis(message) => Self::Redis(message.clone()),
            DataLayerError::Sql(message) => Self::Sql(message.clone()),
            DataLayerError::TimedOut(message) => Self::TimedOut(message.clone()),
            DataLayerError::UnexpectedValue(message) => Self::UnexpectedValue(message.clone()),
        }
    }
}

impl SharedDataLayerError {
    fn into_data_layer_error(self) -> DataLayerError {
        match self {
            Self::InvalidConfiguration(message) => DataLayerError::InvalidConfiguration(message),
            Self::InvalidInput(message) => DataLayerError::InvalidInput(message),
            Self::Postgres(message) => DataLayerError::Postgres(message),
            Self::Redis(message) => DataLayerError::Redis(message),
            Self::Sql(message) => DataLayerError::Sql(message),
            Self::TimedOut(message) => DataLayerError::TimedOut(message),
            Self::UnexpectedValue(message) => DataLayerError::UnexpectedValue(message),
        }
    }
}

fn lookup_cache_key(lookup: &RoutingGroupLookupKey<'_>) -> RoutingGroupCacheKey {
    match lookup {
        RoutingGroupLookupKey::Id(id) => RoutingGroupCacheKey::FindById((*id).to_string()),
        RoutingGroupLookupKey::Name(name) => RoutingGroupCacheKey::FindByName((*name).to_string()),
        RoutingGroupLookupKey::SystemDefault => RoutingGroupCacheKey::FindSystemDefault,
    }
}

fn subject_cache_key(subject: Option<RoutingGroupBindingSubject>) -> Option<&'static str> {
    match subject {
        Some(RoutingGroupBindingSubject::User) => Some("user"),
        Some(RoutingGroupBindingSubject::ApiKey) => Some("api_key"),
        Some(RoutingGroupBindingSubject::UserGroup) => Some("user_group"),
        None => None,
    }
}

#[async_trait]
impl RoutingGroupReadRepository for CachedRoutingGroupReadRepository {
    fn clear_local_cache(&self) {
        self.clear();
    }

    async fn list_routing_groups(&self) -> Result<Vec<StoredRoutingGroup>, DataLayerError> {
        match self
            .get_or_load(RoutingGroupCacheKey::ListGroups, || async {
                self.inner
                    .list_routing_groups()
                    .await
                    .map(RoutingGroupCacheValue::Groups)
            })
            .await?
        {
            RoutingGroupCacheValue::Groups(groups) => Ok(groups),
            _ => Ok(Vec::new()),
        }
    }

    async fn find_routing_group(
        &self,
        lookup: RoutingGroupLookupKey<'_>,
    ) -> Result<Option<StoredRoutingGroup>, DataLayerError> {
        let key = lookup_cache_key(&lookup);
        let lookup_for_load = lookup.clone();
        match self
            .get_or_load(key, move || {
                let lookup = lookup_for_load.clone();
                async move {
                    self.inner
                        .find_routing_group(lookup)
                        .await
                        .map(RoutingGroupCacheValue::Group)
                }
            })
            .await?
        {
            RoutingGroupCacheValue::Group(group) => Ok(group),
            _ => Ok(None),
        }
    }

    async fn list_routing_group_bindings(
        &self,
        query: &RoutingGroupBindingQuery,
    ) -> Result<Vec<StoredRoutingGroupBinding>, DataLayerError> {
        let key = RoutingGroupCacheKey::Bindings {
            group_id: query.group_id.clone(),
            subject_type: subject_cache_key(query.subject_type),
            subject_id: query.subject_id.clone(),
        };
        match self
            .get_or_load(key, || async {
                self.inner
                    .list_routing_group_bindings(query)
                    .await
                    .map(RoutingGroupCacheValue::Bindings)
            })
            .await?
        {
            RoutingGroupCacheValue::Bindings(bindings) => Ok(bindings),
            _ => Ok(Vec::new()),
        }
    }

    async fn has_any_routing_group_binding(&self) -> Result<bool, DataLayerError> {
        match self
            .get_or_load(RoutingGroupCacheKey::HasAnyBinding, || async {
                self.inner
                    .has_any_routing_group_binding()
                    .await
                    .map(RoutingGroupCacheValue::Bool)
            })
            .await?
        {
            RoutingGroupCacheValue::Bool(value) => Ok(value),
            _ => Ok(false),
        }
    }

    async fn list_routing_group_versions(
        &self,
        group_id: &str,
    ) -> Result<Vec<StoredRoutingGroupVersion>, DataLayerError> {
        let key = RoutingGroupCacheKey::Versions(group_id.to_string());
        match self
            .get_or_load(key, || async {
                self.inner
                    .list_routing_group_versions(group_id)
                    .await
                    .map(RoutingGroupCacheValue::Versions)
            })
            .await?
        {
            RoutingGroupCacheValue::Versions(versions) => Ok(versions),
            _ => Ok(Vec::new()),
        }
    }
}

#[cfg(test)]
mod tests;
