use std::any::Any;
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::hash::Hash;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex as StdMutex;
use std::time::Duration;

use aether_cache::ExpiringMap;
use serde_json::Value;
use tokio::sync::futures::OwnedNotified;
use tokio::sync::Notify;

use crate::data::auth::GatewayAuthApiKeySnapshot;

const AUTH_RUNTIME_CACHE_MAX_ENTRIES: usize = 16_384;

#[derive(Debug)]
struct CacheSingleflight<K> {
    inflight: StdMutex<HashMap<K, std::sync::Arc<CacheInflightState>>>,
    // Invalidations advance this generation. A load that started before an
    // invalidation must not publish its stale result after the clear.
    generation: AtomicU64,
}

struct CacheInflightState {
    completed: AtomicBool,
    error: StdMutex<Option<Box<dyn Any + Send + Sync>>>,
    notify: std::sync::Arc<Notify>,
}

impl fmt::Debug for CacheInflightState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CacheInflightState")
            .field("completed", &self.completed.load(Ordering::Acquire))
            .field(
                "has_error",
                &self
                    .error
                    .lock()
                    .map(|error| error.is_some())
                    .unwrap_or(true),
            )
            .finish_non_exhaustive()
    }
}

impl CacheInflightState {
    fn new() -> Self {
        Self {
            completed: AtomicBool::new(false),
            error: StdMutex::new(None),
            notify: std::sync::Arc::new(Notify::new()),
        }
    }

    fn waiter(self: &std::sync::Arc<Self>) -> CacheInflightWaiter {
        CacheInflightWaiter {
            state: std::sync::Arc::clone(self),
            notified: std::sync::Arc::clone(&self.notify).notified_owned(),
        }
    }

    fn complete(&self) {
        self.completed.store(true, Ordering::Release);
        self.notify.notify_waiters();
    }

    fn fail<E>(&self, error: E)
    where
        E: Clone + Send + Sync + 'static,
    {
        if let Ok(mut current) = self.error.lock() {
            *current = Some(Box::new(error));
        }
        self.complete();
    }

    fn error<E>(&self) -> Option<E>
    where
        E: Clone + Send + Sync + 'static,
    {
        // Cache methods are generic over E, so retain the concrete error for
        // same-typed followers. A mismatched caller type safely falls back to
        // the existing retry path instead of receiving the wrong error type.
        self.error
            .lock()
            .ok()
            .and_then(|error| error.as_ref()?.downcast_ref::<E>().cloned())
    }
}

struct CacheInflightWaiter {
    state: std::sync::Arc<CacheInflightState>,
    notified: OwnedNotified,
}

impl CacheInflightWaiter {
    async fn wait<E>(self) -> Result<(), E>
    where
        E: Clone + Send + Sync + 'static,
    {
        let Self { state, notified } = self;
        if state.completed.load(Ordering::Acquire) {
            return state.error().map_or(Ok(()), Err);
        }

        tokio::pin!(notified);
        if notified.as_mut().enable() || state.completed.load(Ordering::Acquire) {
            return state.error().map_or(Ok(()), Err);
        }
        notified.await;
        state.error().map_or(Ok(()), Err)
    }
}

impl<K> Default for CacheSingleflight<K> {
    fn default() -> Self {
        Self {
            inflight: StdMutex::new(HashMap::new()),
            generation: AtomicU64::new(0),
        }
    }
}

enum CacheInflightRegistration<'a, K: Eq + Hash> {
    Leader(CacheInflightGuard<'a, K>),
    Follower(CacheInflightWaiter),
    Bypass,
}

struct CacheInflightGuard<'a, K: Eq + Hash> {
    singleflight: &'a CacheSingleflight<K>,
    key: Option<K>,
    state: std::sync::Arc<CacheInflightState>,
    generation: u64,
}

struct CacheOwnedInflightGuard<K: Eq + Hash> {
    singleflight: std::sync::Arc<CacheSingleflight<K>>,
    key: Option<K>,
    state: std::sync::Arc<CacheInflightState>,
    generation: u64,
}

impl<K> CacheSingleflight<K>
where
    K: Eq + Hash,
{
    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn generation_is_current(&self, generation: u64) -> bool {
        self.generation.load(Ordering::Acquire) == generation
    }

    fn finish(&self, key: &K, state: &std::sync::Arc<CacheInflightState>) {
        let removed = self
            .inflight
            .lock()
            .map(|mut inflight| {
                inflight
                    .get(key)
                    .is_some_and(|current| std::sync::Arc::ptr_eq(current, state))
                    && inflight.remove(key).is_some()
            })
            .unwrap_or(false);
        if removed {
            state.complete();
        }
    }

    fn fail<E>(&self, key: &K, state: &std::sync::Arc<CacheInflightState>, error: E)
    where
        E: Clone + Send + Sync + 'static,
    {
        let removed_current = self
            .inflight
            .lock()
            .map(|mut inflight| {
                if inflight
                    .get(key)
                    .is_some_and(|current| std::sync::Arc::ptr_eq(current, state))
                {
                    inflight.remove(key);
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if removed_current {
            state.fail(error);
        }
    }

    fn clear(&self) {
        let states = self
            .inflight
            .lock()
            .map(|mut inflight| {
                self.generation.fetch_add(1, Ordering::AcqRel);
                inflight.drain().map(|(_, state)| state).collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for state in states {
            state.complete();
        }
    }
}

impl<K> CacheSingleflight<K>
where
    K: Clone + Eq + Hash,
{
    fn register(&self, key: &K) -> CacheInflightRegistration<'_, K> {
        match self.inflight.lock() {
            Ok(mut inflight) => {
                if let Some(state) = inflight.get(key) {
                    // Register while the map lock is held so leader completion
                    // cannot race between lookup and waiter creation.
                    CacheInflightRegistration::Follower(state.waiter())
                } else {
                    let state = std::sync::Arc::new(CacheInflightState::new());
                    inflight.insert(key.clone(), std::sync::Arc::clone(&state));
                    CacheInflightRegistration::Leader(CacheInflightGuard {
                        singleflight: self,
                        key: Some(key.clone()),
                        state,
                        generation: self.generation(),
                    })
                }
            }
            Err(_) => CacheInflightRegistration::Bypass,
        }
    }

    fn try_register_owned_leader(
        self: &std::sync::Arc<Self>,
        key: &K,
    ) -> Option<CacheOwnedInflightGuard<K>> {
        let Ok(mut inflight) = self.inflight.lock() else {
            return None;
        };
        if inflight.contains_key(key) {
            return None;
        }

        let state = std::sync::Arc::new(CacheInflightState::new());
        inflight.insert(key.clone(), std::sync::Arc::clone(&state));
        Some(CacheOwnedInflightGuard {
            singleflight: std::sync::Arc::clone(self),
            key: Some(key.clone()),
            state,
            generation: self.generation(),
        })
    }
}

impl<K> Drop for CacheInflightGuard<'_, K>
where
    K: Eq + Hash,
{
    fn drop(&mut self) {
        if let Some(key) = self.key.take() {
            self.singleflight.finish(&key, &self.state);
        }
    }
}

impl<K> CacheInflightGuard<'_, K>
where
    K: Eq + Hash,
{
    fn generation_is_current(&self) -> bool {
        self.singleflight.generation_is_current(self.generation)
    }

    fn fail<E>(&self, error: E)
    where
        E: Clone + Send + Sync + 'static,
    {
        if let Some(key) = self.key.as_ref() {
            self.singleflight.fail(key, &self.state, error);
        }
    }
}

impl<K> Drop for CacheOwnedInflightGuard<K>
where
    K: Eq + Hash,
{
    fn drop(&mut self) {
        if let Some(key) = self.key.take() {
            self.singleflight.finish(&key, &self.state);
        }
    }
}

impl<K> CacheOwnedInflightGuard<K>
where
    K: Eq + Hash,
{
    fn fail<E>(&self, error: E)
    where
        E: Clone + Send + Sync + 'static,
    {
        if let Some(key) = self.key.as_ref() {
            self.singleflight.fail(key, &self.state, error);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct AuthApiKeyIdentityCacheKey {
    user_id: String,
    api_key_id: String,
}

impl AuthApiKeyIdentityCacheKey {
    pub(crate) fn new(user_id: &str, api_key_id: &str) -> Self {
        Self {
            user_id: user_id.trim().to_string(),
            api_key_id: api_key_id.trim().to_string(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.user_id.is_empty() || self.api_key_id.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct AuthApiKeyFeatureCacheKey {
    user_id: String,
    api_key_id: String,
    is_standalone: bool,
}

impl AuthApiKeyFeatureCacheKey {
    pub(crate) fn new(user_id: &str, api_key_id: &str, is_standalone: bool) -> Self {
        Self {
            user_id: user_id.trim().to_string(),
            api_key_id: api_key_id.trim().to_string(),
            is_standalone,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.api_key_id.is_empty() || (!self.is_standalone && self.user_id.is_empty())
    }
}

#[derive(Debug, Default)]
pub(crate) struct AuthSnapshotCache {
    entries: ExpiringMap<AuthSnapshotCacheKey, Option<GatewayAuthApiKeySnapshot>>,
    singleflight: CacheSingleflight<AuthSnapshotCacheKey>,
    mutation: StdMutex<()>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum AuthSnapshotCacheKey {
    KeyHash(String),
    UserApiKeyIds(AuthApiKeyIdentityCacheKey),
}

impl AuthSnapshotCacheKey {
    pub(crate) fn key_hash(key_hash: &str) -> Self {
        Self::KeyHash(key_hash.trim().to_string())
    }

    pub(crate) fn user_api_key_ids(user_id: &str, api_key_id: &str) -> Self {
        Self::UserApiKeyIds(AuthApiKeyIdentityCacheKey::new(user_id, api_key_id))
    }

    pub(crate) fn is_empty(&self) -> bool {
        match self {
            Self::KeyHash(key_hash) => key_hash.is_empty(),
            Self::UserApiKeyIds(key) => key.is_empty(),
        }
    }
}

impl AuthSnapshotCache {
    pub(crate) fn generation(&self) -> u64 {
        self.singleflight.generation()
    }

    pub(crate) fn get(
        &self,
        key: &AuthSnapshotCacheKey,
        ttl: Duration,
    ) -> Option<Option<GatewayAuthApiKeySnapshot>> {
        self.entries.get_fresh(key, ttl)
    }

    pub(crate) fn insert_if_generation(
        &self,
        key: AuthSnapshotCacheKey,
        value: Option<GatewayAuthApiKeySnapshot>,
        ttl: Duration,
        generation: u64,
    ) {
        let Ok(_mutation) = self.mutation.lock() else {
            return;
        };
        if !self.singleflight.generation_is_current(generation) {
            return;
        }
        self.entries
            .insert(key, value, ttl, AUTH_RUNTIME_CACHE_MAX_ENTRIES);
    }

    pub(crate) async fn get_or_load<E, F, Fut>(
        &self,
        key: AuthSnapshotCacheKey,
        ttl: Duration,
        mut load: F,
    ) -> Result<Option<GatewayAuthApiKeySnapshot>, E>
    where
        E: Clone + Send + Sync + 'static,
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<Option<GatewayAuthApiKeySnapshot>, E>>,
    {
        if let Some(value) = self.get(&key, ttl) {
            return Ok(value);
        }

        loop {
            match self.singleflight.register(&key) {
                CacheInflightRegistration::Bypass => {
                    let generation = self.singleflight.generation();
                    let value = load().await?;
                    self.insert_if_generation(key, value.clone(), ttl, generation);
                    return Ok(value);
                }
                CacheInflightRegistration::Follower(waiter) => {
                    waiter.wait().await?;
                    if let Some(value) = self.get(&key, ttl) {
                        return Ok(value);
                    }
                }
                CacheInflightRegistration::Leader(guard) => {
                    let value = match load().await {
                        Ok(value) => value,
                        Err(error) => {
                            guard.fail(error.clone());
                            return Err(error);
                        }
                    };
                    if guard.generation_is_current() {
                        self.insert_if_generation(key, value.clone(), ttl, guard.generation);
                    }
                    return Ok(value);
                }
            }
        }
    }

    pub(crate) fn clear(&self) {
        let Ok(_mutation) = self.mutation.lock() else {
            return;
        };
        self.entries.clear();
        self.singleflight.clear();
    }
}

#[derive(Debug)]
pub(crate) struct JsonValueCache<K> {
    entries: ExpiringMap<K, Option<Value>>,
    singleflight: CacheSingleflight<K>,
    mutation: StdMutex<()>,
}

impl<K> Default for JsonValueCache<K> {
    fn default() -> Self {
        Self {
            entries: ExpiringMap::default(),
            singleflight: CacheSingleflight::default(),
            mutation: StdMutex::new(()),
        }
    }
}

impl<K> JsonValueCache<K>
where
    K: Clone + Eq + Hash,
{
    pub(crate) fn get(&self, key: &K, ttl: Duration) -> Option<Option<Value>> {
        self.entries.get_fresh(key, ttl)
    }

    pub(crate) fn insert(&self, key: K, value: Option<Value>, ttl: Duration) {
        let Ok(_mutation) = self.mutation.lock() else {
            return;
        };
        self.entries
            .insert(key, value, ttl, AUTH_RUNTIME_CACHE_MAX_ENTRIES);
        self.singleflight.clear();
    }

    fn insert_if_generation(&self, key: K, value: Option<Value>, ttl: Duration, generation: u64) {
        let Ok(_mutation) = self.mutation.lock() else {
            return;
        };
        if !self.singleflight.generation_is_current(generation) {
            return;
        }
        self.entries
            .insert(key, value, ttl, AUTH_RUNTIME_CACHE_MAX_ENTRIES);
    }

    pub(crate) async fn get_or_load<E, F, Fut>(
        &self,
        key: K,
        ttl: Duration,
        mut load: F,
    ) -> Result<Option<Value>, E>
    where
        E: Clone + Send + Sync + 'static,
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<Option<Value>, E>>,
    {
        if let Some(value) = self.get(&key, ttl) {
            return Ok(value);
        }

        loop {
            match self.singleflight.register(&key) {
                CacheInflightRegistration::Bypass => {
                    let generation = self.singleflight.generation();
                    let value = load().await?;
                    self.insert_if_generation(key, value.clone(), ttl, generation);
                    return Ok(value);
                }
                CacheInflightRegistration::Follower(waiter) => {
                    waiter.wait().await?;
                    if let Some(value) = self.get(&key, ttl) {
                        return Ok(value);
                    }
                }
                CacheInflightRegistration::Leader(guard) => {
                    let value = match load().await {
                        Ok(value) => value,
                        Err(error) => {
                            guard.fail(error.clone());
                            return Err(error);
                        }
                    };
                    self.insert_if_generation(key, value.clone(), ttl, guard.generation);
                    return Ok(value);
                }
            }
        }
    }

    pub(crate) fn clear(&self) {
        let Ok(_mutation) = self.mutation.lock() else {
            return;
        };
        self.entries.clear();
        self.singleflight.clear();
    }
}

#[derive(Debug)]
pub(crate) struct ValueCache<K, V> {
    entries: ExpiringMap<K, Option<V>>,
    singleflight: std::sync::Arc<CacheSingleflight<K>>,
    mutation: StdMutex<()>,
}

impl<K, V> Default for ValueCache<K, V> {
    fn default() -> Self {
        Self {
            entries: ExpiringMap::default(),
            singleflight: std::sync::Arc::new(CacheSingleflight::default()),
            mutation: StdMutex::new(()),
        }
    }
}

impl<K, V> ValueCache<K, V>
where
    K: Clone + Eq + Hash + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
{
    pub(crate) fn get(&self, key: &K, ttl: Duration) -> Option<Option<V>> {
        self.entries.get_fresh(key, ttl)
    }

    pub(crate) fn insert(&self, key: K, value: Option<V>, ttl: Duration) {
        let Ok(_mutation) = self.mutation.lock() else {
            return;
        };
        self.entries
            .insert(key, value, ttl, AUTH_RUNTIME_CACHE_MAX_ENTRIES);
        self.singleflight.clear();
    }

    fn insert_if_generation(&self, key: K, value: Option<V>, ttl: Duration, generation: u64) {
        let Ok(_mutation) = self.mutation.lock() else {
            return;
        };
        if !self.singleflight.generation_is_current(generation) {
            return;
        }
        self.entries
            .insert(key, value, ttl, AUTH_RUNTIME_CACHE_MAX_ENTRIES);
    }

    pub(crate) async fn get_or_load<E, F, Fut>(
        &self,
        key: K,
        ttl: Duration,
        load: F,
    ) -> Result<Option<V>, E>
    where
        E: Clone + Send + Sync + 'static,
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<Option<V>, E>>,
    {
        self.get_or_load_if(key, ttl, |_| true, load).await
    }

    /// Some cached values expire earlier than their TTL. Coalesce that refresh
    /// per key too, without clearing concurrent loads for unrelated users.
    pub(crate) async fn get_or_load_if<E, F, Fut>(
        &self,
        key: K,
        ttl: Duration,
        valid: impl Fn(&V) -> bool,
        mut load: F,
    ) -> Result<Option<V>, E>
    where
        E: Clone + Send + Sync + 'static,
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<Option<V>, E>>,
    {
        let fresh = || {
            self.get(&key, ttl)
                .filter(|v| v.as_ref().is_none_or(&valid))
        };
        if let Some(value) = fresh() {
            return Ok(value);
        }

        loop {
            match self.singleflight.register(&key) {
                CacheInflightRegistration::Bypass => {
                    let generation = self.singleflight.generation();
                    let value = load().await?;
                    self.insert_if_generation(key, value.clone(), ttl, generation);
                    return Ok(value);
                }
                CacheInflightRegistration::Follower(waiter) => {
                    waiter.wait().await?;
                    if let Some(value) = fresh() {
                        return Ok(value);
                    }
                }
                CacheInflightRegistration::Leader(guard) => {
                    // The previous leader may have completed between lookup and registration.
                    if let Some(value) = fresh() {
                        return Ok(value);
                    }
                    let value = match load().await {
                        Ok(value) => value,
                        Err(error) => {
                            guard.fail(error.clone());
                            return Err(error);
                        }
                    };
                    self.insert_if_generation(key, value.clone(), ttl, guard.generation);
                    return Ok(value);
                }
            }
        }
    }

    pub(crate) async fn get_or_load_once<E, F, Fut>(
        &self,
        key: K,
        ttl: Duration,
        load: F,
    ) -> Result<Option<V>, E>
    where
        E: Clone + Send + Sync + 'static,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Option<V>, E>>,
    {
        self.get_or_load_once_with_observer(key, ttl, load, CacheLoadObserver::default())
            .await
    }

    pub(crate) async fn get_or_load_once_with_observer<E, F, Fut>(
        &self,
        key: K,
        ttl: Duration,
        load: F,
        observer: CacheLoadObserver,
    ) -> Result<Option<V>, E>
    where
        E: Clone + Send + Sync + 'static,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Option<V>, E>>,
    {
        if let Some(value) = self.get(&key, ttl) {
            observer.hit();
            return Ok(value);
        }
        observer.miss();

        let mut load = Some(load);
        loop {
            match self.singleflight.register(&key) {
                CacheInflightRegistration::Bypass => {
                    let generation = self.singleflight.generation();
                    observer.load();
                    let value =
                        load.take().expect("cache load closure should be available")().await?;
                    self.insert_if_generation(key, value.clone(), ttl, generation);
                    return Ok(value);
                }
                CacheInflightRegistration::Follower(waiter) => {
                    observer.follower_wait();
                    waiter.wait().await?;
                    if let Some(value) = self.get(&key, ttl) {
                        observer.hit();
                        return Ok(value);
                    }
                }
                CacheInflightRegistration::Leader(guard) => {
                    observer.load();
                    let value = match load.take().expect("cache load closure should be available")()
                        .await
                    {
                        Ok(value) => value,
                        Err(error) => {
                            guard.fail(error.clone());
                            return Err(error);
                        }
                    };
                    self.insert_if_generation(key, value.clone(), ttl, guard.generation);
                    return Ok(value);
                }
            }
        }
    }

    pub(crate) async fn get_or_load_once_stale_while_refreshing<E, F, Fut>(
        &self,
        key: K,
        ttl: Duration,
        stale_ttl: Duration,
        load: F,
        observer: CacheLoadObserver,
    ) -> Result<Option<V>, E>
    where
        E: Clone + Send + Sync + 'static,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Option<V>, E>>,
    {
        if let Some((value, age)) = self.entries.get_with_age(&key, stale_ttl) {
            if age <= ttl {
                observer.hit();
                return Ok(value);
            }

            // Keep stale snapshots off the request critical path. The caller's
            // invalidation path clears entries when provider/catalog/routing
            // state changes, and the bounded stale TTL limits passive drift.
            observer.hit();
            return Ok(value);
        }

        observer.miss();
        let mut load = Some(load);
        loop {
            match self.singleflight.register(&key) {
                CacheInflightRegistration::Bypass => {
                    let generation = self.singleflight.generation();
                    observer.load();
                    let value =
                        load.take().expect("cache load closure should be available")().await?;
                    self.insert_if_generation(key, value.clone(), stale_ttl, generation);
                    return Ok(value);
                }
                CacheInflightRegistration::Follower(waiter) => {
                    observer.follower_wait();
                    waiter.wait().await?;
                    if let Some((value, _age)) = self.entries.get_with_age(&key, stale_ttl) {
                        observer.hit();
                        return Ok(value);
                    }
                }
                CacheInflightRegistration::Leader(guard) => {
                    observer.load();
                    let value = match load.take().expect("cache load closure should be available")()
                        .await
                    {
                        Ok(value) => value,
                        Err(error) => {
                            guard.fail(error.clone());
                            return Err(error);
                        }
                    };
                    self.insert_if_generation(key, value.clone(), stale_ttl, guard.generation);
                    return Ok(value);
                }
            }
        }
    }

    pub(crate) async fn get_or_load_once_stale_while_revalidating<
        E,
        ColdLoad,
        ColdFuture,
        BackgroundRefresh,
        BackgroundFuture,
    >(
        self: &std::sync::Arc<Self>,
        key: K,
        ttl: Duration,
        stale_ttl: Duration,
        cold_load: ColdLoad,
        background_refresh: BackgroundRefresh,
        observer: CacheLoadObserver,
    ) -> Result<Option<V>, E>
    where
        K: Send + 'static,
        V: Send + 'static,
        E: Clone + Send + Sync + 'static,
        ColdLoad: FnOnce() -> ColdFuture,
        ColdFuture: Future<Output = Result<Option<V>, E>>,
        BackgroundRefresh: FnOnce() -> BackgroundFuture,
        BackgroundFuture: Future<Output = Result<Option<V>, E>> + Send + 'static,
    {
        let stale_ttl = stale_ttl.max(ttl);
        if let Some((value, age)) = self.entries.get_with_age(&key, stale_ttl) {
            observer.hit();
            if age > ttl {
                if let Some(guard) = self.singleflight.try_register_owned_leader(&key) {
                    observer.load();
                    let cache = std::sync::Arc::clone(self);
                    let generation = guard.generation;
                    // Build the owned refresh future only after this request
                    // wins stale revalidation. Fresh hits never clone the
                    // caller's plan/candidate inputs.
                    let refresh = background_refresh();
                    tokio::spawn(async move {
                        match refresh.await {
                            Ok(refreshed) => {
                                cache.insert_if_generation(key, refreshed, stale_ttl, generation);
                            }
                            Err(error) => guard.fail(error),
                        }
                        drop(guard);
                    });
                }
            }
            return Ok(value);
        }

        observer.miss();
        let mut cold_load = Some(cold_load);
        loop {
            match self.singleflight.register(&key) {
                CacheInflightRegistration::Bypass => {
                    let generation = self.singleflight.generation();
                    observer.load();
                    let cold_load = cold_load
                        .take()
                        .expect("cache cold-load closure should be available");
                    let value = cold_load().await?;
                    self.insert_if_generation(key, value.clone(), stale_ttl, generation);
                    return Ok(value);
                }
                CacheInflightRegistration::Follower(waiter) => {
                    observer.follower_wait();
                    waiter.wait().await?;
                    if let Some((value, _age)) = self.entries.get_with_age(&key, stale_ttl) {
                        observer.hit();
                        return Ok(value);
                    }
                }
                CacheInflightRegistration::Leader(guard) => {
                    observer.load();
                    let cold_load = cold_load
                        .take()
                        .expect("cache cold-load closure should be available");
                    let value = match cold_load().await {
                        Ok(value) => value,
                        Err(error) => {
                            guard.fail(error.clone());
                            return Err(error);
                        }
                    };
                    self.insert_if_generation(key, value.clone(), stale_ttl, guard.generation);
                    return Ok(value);
                }
            }
        }
    }

    pub(crate) fn clear(&self) {
        let Ok(_mutation) = self.mutation.lock() else {
            return;
        };
        self.entries.clear();
        self.singleflight.clear();
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct CacheLoadObserver {
    on_hit: Option<fn()>,
    on_miss: Option<fn()>,
    on_load: Option<fn()>,
    on_follower_wait: Option<fn()>,
}

impl CacheLoadObserver {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn on_hit(mut self, callback: fn()) -> Self {
        self.on_hit = Some(callback);
        self
    }

    pub(crate) fn on_miss(mut self, callback: fn()) -> Self {
        self.on_miss = Some(callback);
        self
    }

    pub(crate) fn on_load(mut self, callback: fn()) -> Self {
        self.on_load = Some(callback);
        self
    }

    pub(crate) fn on_follower_wait(mut self, callback: fn()) -> Self {
        self.on_follower_wait = Some(callback);
        self
    }

    fn hit(self) {
        if let Some(callback) = self.on_hit {
            callback();
        }
    }

    fn miss(self) {
        if let Some(callback) = self.on_miss {
            callback();
        }
    }

    fn load(self) {
        if let Some(callback) = self.on_load {
            callback();
        }
    }

    fn follower_wait(self) {
        if let Some(callback) = self.on_follower_wait {
            callback();
        }
    }
}

#[cfg(test)]
mod tests;
