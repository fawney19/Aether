use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::{Barrier, Semaphore};

use super::*;

#[derive(Default)]
struct CountingRoutingGroupReadRepository {
    list_calls: AtomicUsize,
    has_any_binding_calls: AtomicUsize,
}

#[async_trait]
impl RoutingGroupReadRepository for CountingRoutingGroupReadRepository {
    async fn list_routing_groups(&self) -> Result<Vec<StoredRoutingGroup>, DataLayerError> {
        self.list_calls.fetch_add(1, Ordering::AcqRel);
        Ok(Vec::new())
    }

    async fn find_routing_group(
        &self,
        _lookup: RoutingGroupLookupKey<'_>,
    ) -> Result<Option<StoredRoutingGroup>, DataLayerError> {
        Ok(None)
    }

    async fn list_routing_group_bindings(
        &self,
        _query: &RoutingGroupBindingQuery,
    ) -> Result<Vec<StoredRoutingGroupBinding>, DataLayerError> {
        Ok(Vec::new())
    }

    async fn has_any_routing_group_binding(&self) -> Result<bool, DataLayerError> {
        self.has_any_binding_calls.fetch_add(1, Ordering::AcqRel);
        Ok(false)
    }

    async fn list_routing_group_versions(
        &self,
        _group_id: &str,
    ) -> Result<Vec<StoredRoutingGroupVersion>, DataLayerError> {
        Ok(Vec::new())
    }
}

#[derive(Clone, Copy)]
enum ControlledHasAnyBindingBehavior {
    WaitThenSuccess(bool),
    WaitThenError,
    FirstWaitFalseThenTrue,
    FirstPendingThenTrue,
}

struct ControlledRoutingGroupReadRepository {
    behavior: ControlledHasAnyBindingBehavior,
    has_any_binding_calls: AtomicUsize,
    started: Semaphore,
    release: Semaphore,
}

impl ControlledRoutingGroupReadRepository {
    fn new(behavior: ControlledHasAnyBindingBehavior) -> Self {
        Self {
            behavior,
            has_any_binding_calls: AtomicUsize::new(0),
            started: Semaphore::new(0),
            release: Semaphore::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.has_any_binding_calls.load(Ordering::Acquire)
    }

    async fn wait_until_started(&self) {
        self.started
            .acquire()
            .await
            .expect("started semaphore should remain open")
            .forget();
    }

    async fn wait_for_release(&self) {
        self.release
            .acquire()
            .await
            .expect("release semaphore should remain open")
            .forget();
    }
}

#[async_trait]
impl RoutingGroupReadRepository for ControlledRoutingGroupReadRepository {
    async fn list_routing_groups(&self) -> Result<Vec<StoredRoutingGroup>, DataLayerError> {
        Ok(Vec::new())
    }

    async fn find_routing_group(
        &self,
        _lookup: RoutingGroupLookupKey<'_>,
    ) -> Result<Option<StoredRoutingGroup>, DataLayerError> {
        Ok(None)
    }

    async fn list_routing_group_bindings(
        &self,
        _query: &RoutingGroupBindingQuery,
    ) -> Result<Vec<StoredRoutingGroupBinding>, DataLayerError> {
        Ok(Vec::new())
    }

    async fn has_any_routing_group_binding(&self) -> Result<bool, DataLayerError> {
        let call = self.has_any_binding_calls.fetch_add(1, Ordering::AcqRel) + 1;
        self.started.add_permits(1);
        match self.behavior {
            ControlledHasAnyBindingBehavior::WaitThenSuccess(value) => {
                self.wait_for_release().await;
                Ok(value)
            }
            ControlledHasAnyBindingBehavior::WaitThenError => {
                self.wait_for_release().await;
                Err(DataLayerError::TimedOut(
                    "shared routing load error".to_string(),
                ))
            }
            ControlledHasAnyBindingBehavior::FirstWaitFalseThenTrue if call == 1 => {
                self.wait_for_release().await;
                Ok(false)
            }
            ControlledHasAnyBindingBehavior::FirstPendingThenTrue if call == 1 => {
                std::future::pending().await
            }
            ControlledHasAnyBindingBehavior::FirstWaitFalseThenTrue
            | ControlledHasAnyBindingBehavior::FirstPendingThenTrue => Ok(true),
        }
    }

    async fn list_routing_group_versions(
        &self,
        _group_id: &str,
    ) -> Result<Vec<StoredRoutingGroupVersion>, DataLayerError> {
        Ok(Vec::new())
    }
}

async fn wait_for_same_key_inflight_participants(
    repository: &CachedRoutingGroupReadRepository,
    participants: usize,
) {
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let participant_count = repository
                .inflight
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&RoutingGroupCacheKey::HasAnyBinding)
                .map(Arc::strong_count)
                .unwrap_or_default();
            // One Arc is retained by the map and every active request
            // owns one through its leader guard or follower state.
            if participant_count > participants {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("all same-key requests should join one inflight load");
}

#[tokio::test]
async fn clear_local_cache_forces_next_load() {
    let inner = Arc::new(CountingRoutingGroupReadRepository::default());
    let repository = CachedRoutingGroupReadRepository::new(inner.clone());

    repository
        .list_routing_groups()
        .await
        .expect("initial list should load");
    repository
        .list_routing_groups()
        .await
        .expect("cached list should load");
    assert_eq!(inner.list_calls.load(Ordering::Acquire), 1);

    assert!(!repository
        .has_any_routing_group_binding()
        .await
        .expect("initial binding existence should load"));
    assert!(!repository
        .has_any_routing_group_binding()
        .await
        .expect("cached binding existence should load"));
    assert_eq!(inner.has_any_binding_calls.load(Ordering::Acquire), 1);

    repository.clear_local_cache();
    repository
        .list_routing_groups()
        .await
        .expect("cleared list should reload");
    assert_eq!(inner.list_calls.load(Ordering::Acquire), 2);
    assert!(!repository
        .has_any_routing_group_binding()
        .await
        .expect("cleared binding existence should reload"));
    assert_eq!(inner.has_any_binding_calls.load(Ordering::Acquire), 2);
}

#[tokio::test]
async fn follower_does_not_miss_completion_before_first_poll() {
    let inner = Arc::new(CountingRoutingGroupReadRepository::default());
    let repository = CachedRoutingGroupReadRepository::new(inner);
    let key = RoutingGroupCacheKey::HasAnyBinding;
    let mut leader = match repository.register_inflight(&key) {
        RoutingGroupInflightRegistration::Leader(leader) => leader,
        _ => panic!("first registration should lead"),
    };
    let follower = match repository.register_inflight(&key) {
        RoutingGroupInflightRegistration::Follower(state) => state,
        _ => panic!("second registration should follow"),
    };

    // Complete before the follower wait future is created or polled. A
    // bare notify_waiters().await sequence would sleep forever here.
    leader.finish(RoutingGroupInflightCompletion::Loaded(
        RoutingGroupCacheValue::Bool(true),
    ));
    tokio::time::timeout(Duration::from_millis(100), follower.wait())
        .await
        .expect("completed follower should not miss the broadcast");
    assert!(matches!(
        repository.follower_completion(&follower),
        Some(RoutingGroupInflightCompletion::Loaded(
            RoutingGroupCacheValue::Bool(true)
        ))
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_same_key_requests_share_one_completed_load() {
    const TASKS: usize = 64;

    let inner = Arc::new(ControlledRoutingGroupReadRepository::new(
        ControlledHasAnyBindingBehavior::WaitThenSuccess(true),
    ));
    let repository = Arc::new(CachedRoutingGroupReadRepository::new(inner.clone()));
    let barrier = Arc::new(Barrier::new(TASKS + 1));
    let mut tasks = Vec::with_capacity(TASKS);
    for _ in 0..TASKS {
        let repository = Arc::clone(&repository);
        let barrier = Arc::clone(&barrier);
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            repository.has_any_routing_group_binding().await
        }));
    }

    barrier.wait().await;
    inner.wait_until_started().await;
    wait_for_same_key_inflight_participants(&repository, TASKS).await;
    inner.release.add_permits(TASKS);

    for task in tasks {
        assert!(task
            .await
            .expect("request task should finish")
            .expect("shared load should succeed"));
    }
    assert_eq!(inner.calls(), 1);
    assert!(repository
        .inflight
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_same_key_followers_share_leader_error() {
    const TASKS: usize = 32;

    let inner = Arc::new(ControlledRoutingGroupReadRepository::new(
        ControlledHasAnyBindingBehavior::WaitThenError,
    ));
    let repository = Arc::new(CachedRoutingGroupReadRepository::new(inner.clone()));
    let barrier = Arc::new(Barrier::new(TASKS + 1));
    let mut tasks = Vec::with_capacity(TASKS);
    for _ in 0..TASKS {
        let repository = Arc::clone(&repository);
        let barrier = Arc::clone(&barrier);
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            repository.has_any_routing_group_binding().await
        }));
    }

    barrier.wait().await;
    inner.wait_until_started().await;
    wait_for_same_key_inflight_participants(&repository, TASKS).await;
    inner.release.add_permits(TASKS);

    for task in tasks {
        let error = task
            .await
            .expect("request task should finish")
            .expect_err("shared load should fail");
        assert!(matches!(
            error,
            DataLayerError::TimedOut(message) if message == "shared routing load error"
        ));
    }
    assert_eq!(inner.calls(), 1);
}

#[tokio::test]
async fn cancelled_leader_wakes_follower_for_retry() {
    let inner = Arc::new(ControlledRoutingGroupReadRepository::new(
        ControlledHasAnyBindingBehavior::FirstPendingThenTrue,
    ));
    let repository = Arc::new(CachedRoutingGroupReadRepository::new(inner.clone()));
    let leader_repository = Arc::clone(&repository);
    let leader =
        tokio::spawn(async move { leader_repository.has_any_routing_group_binding().await });
    inner.wait_until_started().await;

    let follower_repository = Arc::clone(&repository);
    let follower =
        tokio::spawn(async move { follower_repository.has_any_routing_group_binding().await });
    wait_for_same_key_inflight_participants(&repository, 2).await;
    leader.abort();
    let _ = leader.await;

    assert!(tokio::time::timeout(Duration::from_secs(1), follower)
        .await
        .expect("follower should not remain stuck after leader cancellation")
        .expect("follower task should finish")
        .expect("retried load should succeed"));
    assert_eq!(inner.calls(), 2);
}

#[tokio::test]
async fn clear_wakes_followers_and_rejects_old_generation_publication() {
    let inner = Arc::new(ControlledRoutingGroupReadRepository::new(
        ControlledHasAnyBindingBehavior::FirstWaitFalseThenTrue,
    ));
    let repository = Arc::new(CachedRoutingGroupReadRepository::new(inner.clone()));
    let leader_repository = Arc::clone(&repository);
    let leader =
        tokio::spawn(async move { leader_repository.has_any_routing_group_binding().await });
    inner.wait_until_started().await;

    let follower_repository = Arc::clone(&repository);
    let follower =
        tokio::spawn(async move { follower_repository.has_any_routing_group_binding().await });
    wait_for_same_key_inflight_participants(&repository, 2).await;
    repository.clear_local_cache();

    assert!(tokio::time::timeout(Duration::from_secs(1), follower)
        .await
        .expect("clear should wake the follower")
        .expect("follower task should finish")
        .expect("new-generation load should succeed"));
    assert_eq!(inner.calls(), 2);

    inner.release.add_permits(1);
    assert!(!leader
        .await
        .expect("old leader task should finish")
        .expect("old leader load should succeed"));
    assert!(repository
        .has_any_routing_group_binding()
        .await
        .expect("new-generation value should remain cached"));
    assert_eq!(inner.calls(), 2);
}

#[test]
fn capacity_full_cancelled_follower_can_retry_after_repeated_clear() {
    let inner = Arc::new(CountingRoutingGroupReadRepository::default());
    let repository = CachedRoutingGroupReadRepository::new(inner);
    let key = RoutingGroupCacheKey::HasAnyBinding;
    let mut active = Vec::with_capacity(ROUTING_GROUP_CACHE_MAX_INFLIGHT);

    for _ in 0..ROUTING_GROUP_CACHE_MAX_INFLIGHT - 1 {
        let leader = match repository.register_inflight(&key) {
            RoutingGroupInflightRegistration::Leader(guard) => guard,
            _ => panic!("each available permit should admit one leader"),
        };
        active.push(leader);
        repository.clear();
    }

    let current = match repository.register_inflight(&key) {
        RoutingGroupInflightRegistration::Leader(guard) => guard,
        _ => panic!("the final available permit should admit a leader"),
    };
    let follower = match repository.register_inflight(&key) {
        RoutingGroupInflightRegistration::Follower(state) => state,
        _ => panic!("the same-key request should follow at full capacity"),
    };
    assert_eq!(repository.admission.available_permits(), 0);
    assert!(matches!(
        repository.register_inflight(&RoutingGroupCacheKey::ListGroups),
        RoutingGroupInflightRegistration::Saturated
    ));

    drop(current);
    assert!(matches!(
        repository.follower_completion(&follower),
        Some(RoutingGroupInflightCompletion::Cancelled)
    ));
    let mut replacement = match repository.register_inflight(&key) {
        RoutingGroupInflightRegistration::Leader(guard) => guard,
        _ => panic!("cancelled follower retry should use the released permit"),
    };
    replacement.finish(RoutingGroupInflightCompletion::Cancelled);
    assert_eq!(repository.admission.available_permits(), 1);
}
