use super::*;
use std::future::pending;
use std::sync::atomic::AtomicUsize;

struct StubCandidateSelectionRepository {
    calls: AtomicUsize,
    delay: Duration,
    rows: Vec<StoredMinimalCandidateSelectionRow>,
}

impl StubCandidateSelectionRepository {
    fn new(delay: Duration) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            delay,
            rows: Vec::new(),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    async fn load(&self) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if !self.delay.is_zero() {
            tokio::time::sleep(self.delay).await;
        }
        Ok(self.rows.clone())
    }
}

#[async_trait]
impl MinimalCandidateSelectionReadRepository for StubCandidateSelectionRepository {
    async fn list_for_exact_api_format(
        &self,
        _api_format: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.load().await
    }

    async fn list_for_exact_api_format_and_global_model(
        &self,
        _api_format: &str,
        _global_model_name: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.load().await
    }

    async fn list_for_exact_api_format_and_requested_model(
        &self,
        _api_format: &str,
        _requested_model_name: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.load().await
    }

    async fn list_for_exact_api_format_and_requested_model_page(
        &self,
        _query: &StoredRequestedModelCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.load().await
    }

    async fn list_pool_key_rows_for_group(
        &self,
        _query: &StoredPoolKeyCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.load().await
    }

    async fn list_pool_key_rows_for_group_key_ids(
        &self,
        _query: &StoredPoolKeyCandidateRowsByKeyIdsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.load().await
    }
}

#[tokio::test]
async fn seeded_pages_share_admission_but_cannot_evict_regular_pages() {
    let inner = Arc::new(StubCandidateSelectionRepository::new(Duration::ZERO));
    let cache = CachedMinimalCandidateSelectionReadRepository::new(inner.clone());
    let mut query = StoredPoolKeyCandidateRowsQuery {
        api_format: "openai:chat".into(),
        provider_id: "p".into(),
        endpoint_id: "e".into(),
        model_id: "m".into(),
        selected_provider_model_name: "m".into(),
        order: StoredPoolKeyCandidateOrder::InternalPriority,
        offset: 0,
        limit: 64,
    };
    cache.list_pool_key_rows_for_group(&query).await.unwrap();
    for i in 0..=SEEDED_PAGE_CACHE_MAX_ENTRIES {
        query.order = StoredPoolKeyCandidateOrder::LoadBalance {
            seed: i.to_string(),
        };
        cache.list_pool_key_rows_for_group(&query).await.unwrap();
    }
    assert_eq!(cache.seeded_pages.len(), SEEDED_PAGE_CACHE_MAX_ENTRIES);
    assert_eq!(cache.entries.len(), 1);
    let permits = cache
        .admission
        .try_acquire_many(CANDIDATE_SELECTION_CACHE_MAX_INFLIGHT as u32)
        .unwrap();
    query.order = StoredPoolKeyCandidateOrder::LoadBalance { seed: "new".into() };
    assert!(matches!(
        cache.list_pool_key_rows_for_group(&query).await,
        Err(DataLayerError::TimedOut(_))
    ));
    query.order = StoredPoolKeyCandidateOrder::InternalPriority;
    cache.list_pool_key_rows_for_group(&query).await.unwrap();
    drop(permits);
    assert_eq!(inner.calls(), SEEDED_PAGE_CACHE_MAX_ENTRIES + 2);
    cache.clear_local_cache();
    assert_eq!(cache.entries.len(), 0);
    assert_eq!(cache.seeded_pages.len(), 0);
}

struct FirstLoadPendingThenFastRepository {
    calls: AtomicUsize,
}

impl FirstLoadPendingThenFastRepository {
    fn new() -> Self {
        Self {
            calls: AtomicUsize::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    async fn load(&self) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        if call == 0 {
            pending::<()>().await;
        }
        Ok(Vec::new())
    }
}

#[async_trait]
impl MinimalCandidateSelectionReadRepository for FirstLoadPendingThenFastRepository {
    async fn list_for_exact_api_format(
        &self,
        _api_format: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.load().await
    }

    async fn list_for_exact_api_format_and_global_model(
        &self,
        _api_format: &str,
        _global_model_name: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.load().await
    }

    async fn list_for_exact_api_format_and_requested_model(
        &self,
        _api_format: &str,
        _requested_model_name: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.load().await
    }

    async fn list_for_exact_api_format_and_requested_model_page(
        &self,
        _query: &StoredRequestedModelCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.load().await
    }

    async fn list_pool_key_rows_for_group(
        &self,
        _query: &StoredPoolKeyCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.load().await
    }

    async fn list_pool_key_rows_for_group_key_ids(
        &self,
        _query: &StoredPoolKeyCandidateRowsByKeyIdsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.load().await
    }
}

#[tokio::test]
async fn candidate_selection_cache_coalesces_concurrent_loads() {
    let inner = Arc::new(StubCandidateSelectionRepository::new(
        Duration::from_millis(25),
    ));
    let cache = Arc::new(CachedMinimalCandidateSelectionReadRepository::new(
        inner.clone(),
    ));
    let mut tasks = Vec::new();

    for _ in 0..16 {
        let cache = cache.clone();
        tasks.push(tokio::spawn(async move {
            cache.list_for_exact_api_format("openai").await.unwrap();
        }));
    }

    for task in tasks {
        task.await.unwrap();
    }

    assert_eq!(inner.calls(), 1);
}

#[tokio::test]
async fn candidate_selection_cache_only_notifies_matching_inflight_key() {
    let inner = Arc::new(StubCandidateSelectionRepository::new(Duration::ZERO));
    let cache = CachedMinimalCandidateSelectionReadRepository::new(inner);
    let key_a = CandidateSelectionCacheKey::ApiFormat {
        api_format: "openai:chat".to_string(),
    };
    let key_b = CandidateSelectionCacheKey::ApiFormat {
        api_format: "anthropic:messages".to_string(),
    };

    let mut leader_a = match cache.register_inflight(&key_a) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("first key registration should lead"),
    };
    let mut leader_b = match cache.register_inflight(&key_b) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("second key registration should lead independently"),
    };
    let state_a = match cache.register_inflight(&key_a) {
        InflightRegistration::Follower(state) => state,
        _ => panic!("duplicate key registration should follow"),
    };

    leader_b.finish(None);
    assert!(
        tokio::time::timeout(Duration::from_millis(10), state_a.wait())
            .await
            .is_err(),
        "completing another key must not wake this follower"
    );
    leader_a.finish(None);
    tokio::time::timeout(Duration::from_millis(100), state_a.wait())
        .await
        .expect("completing the matching key must wake its follower")
        .expect("successful completion should not publish an error");
    assert!(cache.inflight.lock().unwrap().is_empty());
}

#[tokio::test]
async fn candidate_selection_cache_follower_observes_completion_before_first_poll() {
    let inner = Arc::new(StubCandidateSelectionRepository::new(Duration::ZERO));
    let cache = CachedMinimalCandidateSelectionReadRepository::new(inner);
    let key = CandidateSelectionCacheKey::ApiFormat {
        api_format: "openai:chat".to_string(),
    };

    let mut leader = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let state = match cache.register_inflight(&key) {
        InflightRegistration::Follower(state) => state,
        _ => panic!("second registration should follow"),
    };

    // Complete before wait() is constructed or polled. notify_waiters()
    // alone would lose this notification and wait for the full timeout.
    leader.finish(None);
    tokio::time::timeout(Duration::from_millis(100), state.wait())
        .await
        .expect("completed follower must not miss the broadcast")
        .expect("successful completion should not publish an error");
}

#[tokio::test]
async fn candidate_selection_cache_shares_leader_failure() {
    let inner = Arc::new(StubCandidateSelectionRepository::new(Duration::ZERO));
    let cache = CachedMinimalCandidateSelectionReadRepository::new(inner);
    let key = CandidateSelectionCacheKey::ApiFormat {
        api_format: "openai:chat".to_string(),
    };
    let mut leader = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let state = match cache.register_inflight(&key) {
        InflightRegistration::Follower(state) => state,
        _ => panic!("second registration should follow"),
    };

    leader.finish(Some(DataLayerError::Sql(
        "forced candidate cache load failure".to_string(),
    )));
    let error = tokio::time::timeout(Duration::from_millis(100), state.wait())
        .await
        .expect("failed load should release its follower")
        .expect_err("follower should observe the leader failure");
    assert_eq!(
        error.to_string(),
        "sql error: forced candidate cache load failure"
    );
    assert!(cache.inflight.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn candidate_selection_cache_broadcasts_to_all_same_key_followers() {
    const FOLLOWERS: usize = 64;

    let inner = Arc::new(StubCandidateSelectionRepository::new(Duration::ZERO));
    let cache = CachedMinimalCandidateSelectionReadRepository::new(inner);
    let key = CandidateSelectionCacheKey::ApiFormat {
        api_format: "openai:chat".to_string(),
    };
    let mut leader = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };

    let mut tasks = Vec::with_capacity(FOLLOWERS);
    for _ in 0..FOLLOWERS {
        let state = match cache.register_inflight(&key) {
            InflightRegistration::Follower(state) => state,
            _ => panic!("same-key registration should follow"),
        };
        tasks.push(tokio::spawn(async move { state.wait().await }));
    }

    tokio::task::yield_now().await;
    leader.finish(None);
    for task in tasks {
        tokio::time::timeout(Duration::from_millis(250), task)
            .await
            .expect("all same-key followers should receive completion")
            .expect("follower task should finish")
            .expect("successful completion should not publish an error");
    }
}

#[tokio::test]
async fn candidate_selection_cache_cancelled_guard_wakes_registered_follower() {
    let inner = Arc::new(StubCandidateSelectionRepository::new(Duration::ZERO));
    let cache = CachedMinimalCandidateSelectionReadRepository::new(inner);
    let key = CandidateSelectionCacheKey::ApiFormat {
        api_format: "openai:chat".to_string(),
    };
    let guard = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let state = match cache.register_inflight(&key) {
        InflightRegistration::Follower(state) => state,
        _ => panic!("second registration should follow"),
    };

    drop(guard);
    tokio::time::timeout(Duration::from_millis(100), state.wait())
        .await
        .expect("leader cancellation must wake an existing follower")
        .expect("leader cancellation should allow a retry");
    assert!(cache.inflight.lock().unwrap().is_empty());
}

#[tokio::test]
async fn candidate_selection_cache_clear_wakes_follower_and_old_guard_keeps_new_flight() {
    let inner = Arc::new(StubCandidateSelectionRepository::new(Duration::ZERO));
    let cache = CachedMinimalCandidateSelectionReadRepository::new(inner);
    let key = CandidateSelectionCacheKey::ApiFormat {
        api_format: "openai:chat".to_string(),
    };
    let old_guard = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let old_state = match cache.register_inflight(&key) {
        InflightRegistration::Follower(state) => state,
        _ => panic!("second registration should follow"),
    };
    let old_epoch = old_guard.epoch();

    cache.clear();
    assert!(cache.epoch.load(Ordering::Acquire) > old_epoch);
    let mut new_guard = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("registration after clear should lead"),
    };
    assert_ne!(old_guard.epoch(), new_guard.epoch());

    // Dropping the invalidated leader's RAII guard must not remove the
    // new flight created for the same key after clear().
    drop(old_guard);
    assert!(cache
        .inflight
        .lock()
        .unwrap()
        .get(&key)
        .is_some_and(|current| Arc::ptr_eq(current, &new_guard.state)));
    tokio::time::timeout(Duration::from_millis(100), old_state.wait())
        .await
        .expect("clear must wake followers of the invalidated flight")
        .expect("clear should allow a retry");

    new_guard.finish(None);
    assert!(cache.inflight.lock().unwrap().is_empty());
}

#[tokio::test]
async fn candidate_selection_cache_clear_invalidates_entries() {
    let inner = Arc::new(StubCandidateSelectionRepository::new(Duration::ZERO));
    let cache = CachedMinimalCandidateSelectionReadRepository::new(inner.clone());

    cache.list_for_exact_api_format("openai").await.unwrap();
    cache.list_for_exact_api_format("openai").await.unwrap();
    assert_eq!(inner.calls(), 1);

    cache.clear_local_cache();
    cache.list_for_exact_api_format("openai").await.unwrap();
    assert_eq!(inner.calls(), 2);
}

#[test]
fn candidate_selection_cache_rejects_publication_from_pre_clear_flight() {
    let inner = Arc::new(StubCandidateSelectionRepository::new(Duration::ZERO));
    let cache = CachedMinimalCandidateSelectionReadRepository::new(inner);
    let key = CandidateSelectionCacheKey::ApiFormat {
        api_format: "openai:chat".to_string(),
    };
    let mut stale_leader = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };

    cache.clear();
    stale_leader.finish_loaded(Vec::new());

    assert!(cache
        .entries
        .get_fresh(&key, CANDIDATE_SELECTION_CACHE_TTL)
        .is_none());
}

#[test]
fn candidate_selection_cache_clear_keeps_active_load_admission_bounded() {
    let inner = Arc::new(StubCandidateSelectionRepository::new(Duration::ZERO));
    let mut cache = CachedMinimalCandidateSelectionReadRepository::new(inner);
    cache.admission = Arc::new(Semaphore::new(2));
    let key = CandidateSelectionCacheKey::ApiFormat {
        api_format: "openai:chat".to_string(),
    };
    let mut detached_leaders = Vec::new();

    for _ in 0..2 {
        let leader = match cache.register_inflight(&key) {
            InflightRegistration::Leader(guard) => guard,
            _ => panic!("load below the hard active limit should lead"),
        };
        cache.clear();
        detached_leaders.push(leader);
    }

    assert_eq!(cache.admission.available_permits(), 0);
    assert!(matches!(
        cache.register_inflight(&key),
        InflightRegistration::Saturated
    ));
    drop(detached_leaders);
    assert_eq!(cache.admission.available_permits(), 2);
    assert!(matches!(
        cache.register_inflight(&key),
        InflightRegistration::Leader(_)
    ));
}

#[test]
fn candidate_selection_cache_expired_leader_cannot_publish_over_replacement() {
    let inner = Arc::new(StubCandidateSelectionRepository::new(Duration::ZERO));
    let cache = CachedMinimalCandidateSelectionReadRepository::new(inner);
    let key = CandidateSelectionCacheKey::ApiFormat {
        api_format: "openai:chat".to_string(),
    };
    let mut old_leader = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let old_state = Arc::clone(&old_leader.state);
    cache.expire_inflight(&key, &old_state);
    let mut replacement = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("expiration should allow a replacement leader"),
    };
    assert_eq!(old_leader.epoch(), replacement.epoch());

    old_leader.finish_loaded(vec![sample_row("stale-key", 1)]);
    assert!(cache
        .entries
        .get_fresh(&key, CANDIDATE_SELECTION_CACHE_TTL)
        .is_none());

    replacement.finish_loaded(vec![sample_row("fresh-key", 2)]);
    let cached = cache
        .entries
        .get_fresh(&key, CANDIDATE_SELECTION_CACHE_TTL)
        .expect("replacement should publish");
    assert_eq!(cached[0].key_id, "fresh-key");
}

#[tokio::test]
async fn candidate_selection_cache_rechecks_fresh_entry_after_leader_registration() {
    let inner = Arc::new(StubCandidateSelectionRepository::new(Duration::ZERO));
    let cache = CachedMinimalCandidateSelectionReadRepository::new(inner);
    let key = CandidateSelectionCacheKey::ApiFormat {
        api_format: "openai:chat".to_string(),
    };
    let expected = vec![sample_row("cached-key", 1)];
    cache.entries.insert(
        key.clone(),
        expected.clone(),
        CANDIDATE_SELECTION_CACHE_TTL,
        CANDIDATE_SELECTION_CACHE_MAX_ENTRIES,
    );
    let loads = AtomicUsize::new(0);

    // Exercise the post-initial-miss path directly to model a concurrent
    // writer filling the cache immediately before flight registration.
    let rows = cache
        .load_after_cache_miss(key, || async {
            loads.fetch_add(1, Ordering::SeqCst);
            Ok(Vec::new())
        })
        .await
        .expect("fresh entry should satisfy the lookup");

    assert_eq!(rows, expected);
    assert_eq!(loads.load(Ordering::SeqCst), 0);
    assert!(cache.inflight.lock().unwrap().is_empty());
}

#[tokio::test]
async fn candidate_selection_cache_keys_api_format_pages_by_offset() {
    let inner = Arc::new(StubCandidateSelectionRepository::new(Duration::ZERO));
    let cache = CachedMinimalCandidateSelectionReadRepository::new(inner.clone());
    let first = StoredApiFormatCandidateRowsQuery {
        api_format: "openai:chat".to_string(),
        offset: 0,
        limit: 256,
    };
    let second = StoredApiFormatCandidateRowsQuery {
        offset: 256,
        ..first.clone()
    };

    cache
        .list_for_exact_api_format_page(&first)
        .await
        .expect("first page should load");
    cache
        .list_for_exact_api_format_page(&first)
        .await
        .expect("first page should be cached");
    cache
        .list_for_exact_api_format_page(&second)
        .await
        .expect("second page should load independently");

    assert_eq!(inner.calls(), 2);
}

#[tokio::test]
async fn candidate_selection_cache_releases_inflight_when_leader_is_cancelled() {
    let inner = Arc::new(FirstLoadPendingThenFastRepository::new());
    let cache = Arc::new(CachedMinimalCandidateSelectionReadRepository::new(
        inner.clone(),
    ));
    let leader_cache = cache.clone();
    let leader = tokio::spawn(async move {
        leader_cache
            .list_for_exact_api_format_and_requested_model_page(
                &StoredRequestedModelCandidateRowsQuery {
                    api_format: "openai:chat".to_string(),
                    requested_model_name: "gpt-5.5".to_string(),
                    offset: 0,
                    limit: 64,
                },
            )
            .await
    });

    tokio::time::sleep(Duration::from_millis(10)).await;
    leader.abort();
    let _ = leader.await;

    tokio::time::timeout(
        Duration::from_millis(200),
        cache.list_for_exact_api_format_and_requested_model_page(
            &StoredRequestedModelCandidateRowsQuery {
                api_format: "openai:chat".to_string(),
                requested_model_name: "gpt-5.5".to_string(),
                offset: 0,
                limit: 64,
            },
        ),
    )
    .await
    .expect("cancelled leader must not leave a permanent inflight wait")
    .unwrap();
    assert_eq!(inner.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn slow_first_pool_page_keeps_one_load_for_all_waiters() {
    // Longer than the old test-only deadline for both the loader and its waiters.
    let inner = Arc::new(StubCandidateSelectionRepository {
        calls: AtomicUsize::new(0),
        delay: Duration::from_millis(250),
        rows: vec![sample_row("key-a", 1)],
    });
    let cache = CachedMinimalCandidateSelectionReadRepository::new(inner.clone());
    let page = StoredPoolKeyCandidateRowsQuery {
        api_format: "openai:chat".into(),
        provider_id: "provider-1".into(),
        endpoint_id: "endpoint-1".into(),
        model_id: "model-1".into(),
        selected_provider_model_name: "mock-model".into(),
        order: StoredPoolKeyCandidateOrder::LoadBalance {
            seed: "cold".into(),
        },
        offset: 0,
        limit: 64,
    };
    let (first, second) = tokio::join!(
        cache.list_pool_key_rows_for_group(&page),
        cache.list_pool_key_rows_for_group(&page),
    );
    assert_eq!(first.unwrap()[0].key_id, "key-a");
    assert_eq!(second.unwrap()[0].key_id, "key-a");
    assert_eq!(inner.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn candidate_selection_cache_times_out_and_clears_stuck_load() {
    let inner = Arc::new(FirstLoadPendingThenFastRepository::new());
    let cache = CachedMinimalCandidateSelectionReadRepository::new(inner.clone());
    let started = tokio::time::Instant::now();
    let err = cache
        .list_for_exact_api_format_and_requested_model_page(
            &StoredRequestedModelCandidateRowsQuery {
                api_format: "openai:chat".to_string(),
                requested_model_name: "gpt-5.5".to_string(),
                offset: 0,
                limit: 64,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(err, DataLayerError::TimedOut(_)));
    assert!(started.elapsed() >= CANDIDATE_SELECTION_CACHE_LOAD_TIMEOUT);
    assert!(cache.inflight.lock().unwrap().is_empty());
    assert_eq!(
        cache.admission.available_permits(),
        CANDIDATE_SELECTION_CACHE_MAX_INFLIGHT
    );

    cache
        .list_for_exact_api_format_and_requested_model_page(
            &StoredRequestedModelCandidateRowsQuery {
                api_format: "openai:chat".to_string(),
                requested_model_name: "gpt-5.5".to_string(),
                offset: 0,
                limit: 64,
            },
        )
        .await
        .unwrap();
    assert_eq!(inner.calls(), 2);
}

#[tokio::test]
async fn candidate_selection_cache_clear_releases_inflight_waiters() {
    let inner = Arc::new(FirstLoadPendingThenFastRepository::new());
    let cache = Arc::new(CachedMinimalCandidateSelectionReadRepository::new(
        inner.clone(),
    ));
    let leader_cache = cache.clone();
    let leader = tokio::spawn(async move {
        leader_cache
            .list_for_exact_api_format_and_requested_model_page(
                &StoredRequestedModelCandidateRowsQuery {
                    api_format: "openai:chat".to_string(),
                    requested_model_name: "gpt-5.5".to_string(),
                    offset: 0,
                    limit: 64,
                },
            )
            .await
    });
    tokio::time::sleep(Duration::from_millis(10)).await;

    cache.clear_local_cache();
    tokio::time::timeout(
        Duration::from_millis(200),
        cache.list_for_exact_api_format_and_requested_model_page(
            &StoredRequestedModelCandidateRowsQuery {
                api_format: "openai:chat".to_string(),
                requested_model_name: "gpt-5.5".to_string(),
                offset: 0,
                limit: 64,
            },
        ),
    )
    .await
    .expect("cache clear must release stale inflight waiters")
    .unwrap();
    assert_eq!(inner.calls(), 2);
    leader.abort();
    let _ = leader.await;
}

#[tokio::test]
async fn candidate_selection_load_balance_cache_keeps_seed_specific_entries() {
    let inner = Arc::new(StubCandidateSelectionRepository {
        calls: AtomicUsize::new(0),
        delay: Duration::ZERO,
        rows: vec![
            sample_row("key-a", 1),
            sample_row("key-b", 2),
            sample_row("key-c", 3),
        ],
    });
    let cache = CachedMinimalCandidateSelectionReadRepository::new(inner.clone());
    let query = |seed: &str| StoredPoolKeyCandidateRowsQuery {
        api_format: "openai:chat".to_string(),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        model_id: "model-1".to_string(),
        selected_provider_model_name: "mock-model".to_string(),
        order: StoredPoolKeyCandidateOrder::LoadBalance {
            seed: seed.to_string(),
        },
        offset: 0,
        limit: 2,
    };

    let first = cache
        .list_pool_key_rows_for_group(&query("seed-a"))
        .await
        .unwrap();
    let second = cache
        .list_pool_key_rows_for_group(&query("seed-b"))
        .await
        .unwrap();

    assert_eq!(inner.calls(), 2);
    assert_eq!(first.len(), 3);
    assert_eq!(second.len(), 3);

    let third = cache
        .list_pool_key_rows_for_group(&query("seed-a"))
        .await
        .unwrap();
    assert_eq!(inner.calls(), 2);
    assert_eq!(third.len(), 3);
}

fn sample_row(key_id: &str, key_internal_priority: i32) -> StoredMinimalCandidateSelectionRow {
    StoredMinimalCandidateSelectionRow {
        provider_id: "provider-1".to_string(),
        provider_name: "provider".to_string(),
        provider_type: "custom".to_string(),
        provider_priority: 1,
        provider_is_active: true,
        endpoint_id: "endpoint-1".to_string(),
        endpoint_api_format: "openai:chat".to_string(),
        endpoint_api_family: Some("openai".to_string()),
        endpoint_kind: Some("chat".to_string()),
        endpoint_is_active: true,
        key_id: key_id.to_string(),
        key_name: key_id.to_string(),
        key_auth_type: "api_key".to_string(),
        key_is_active: true,
        key_api_formats: Some(vec!["openai:chat".to_string()]),
        key_allowed_models: None,
        key_capabilities: None,
        key_internal_priority,
        key_global_priority_by_format: None,
        model_id: "model-1".to_string(),
        global_model_id: "global-model-1".to_string(),
        global_model_name: "mock-model".to_string(),
        global_model_mappings: None,
        global_model_supports_streaming: Some(true),
        model_provider_model_name: "mock-model".to_string(),
        model_provider_model_mappings: None,
        model_supports_streaming: Some(true),
        model_is_active: true,
        model_is_available: true,
    }
}
