use super::*;

fn leader<'a>(cache: &'a SystemConfigValueCacheState, key: &str) -> SystemConfigValueLoadGuard<'a> {
    match cache.register(key) {
        SystemConfigValueLoadRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    }
}

#[tokio::test]
async fn completion_before_first_poll_releases_system_config_follower() {
    let cache = SystemConfigValueCacheState::default();
    let mut leader = leader(&cache, "key-a");
    let follower = match cache.register("key-a") {
        SystemConfigValueLoadRegistration::Follower(state) => state,
        _ => panic!("second registration should follow"),
    };

    leader.finish_loaded(Some(serde_json::json!({"version": 1})));
    assert!(matches!(
        tokio::time::timeout(Duration::from_millis(100), follower.wait())
            .await
            .expect("completed follower must not miss the notification"),
        SystemConfigValueInflightCompletion::Loaded
    ));
    assert_eq!(
        cache.get("key-a"),
        Some(Some(serde_json::json!({"version": 1})))
    );
}

#[tokio::test]
async fn system_config_follower_receives_leader_failure() {
    let cache = SystemConfigValueCacheState::default();
    let mut leader = leader(&cache, "key-a");
    let follower = match cache.register("key-a") {
        SystemConfigValueLoadRegistration::Follower(state) => state,
        _ => panic!("second registration should follow"),
    };

    leader.finish(SystemConfigValueInflightCompletion::Failed(
        DataLayerError::Sql("forced system config failure".to_string()),
    ));
    let completion = tokio::time::timeout(Duration::from_millis(100), follower.wait())
        .await
        .expect("failed load should release its follower");
    let SystemConfigValueInflightCompletion::Failed(error) = completion else {
        panic!("follower should observe the leader failure");
    };
    assert_eq!(error.to_string(), "sql error: forced system config failure");
}

#[tokio::test]
async fn invalidation_wins_and_old_guard_preserves_replacement() {
    let cache = SystemConfigValueCacheState::default();
    let mut old_leader = leader(&cache, "key-a");
    let old_follower = match cache.register("key-a") {
        SystemConfigValueLoadRegistration::Follower(state) => state,
        _ => panic!("second registration should follow"),
    };

    cache.invalidate("key-a");
    let replacement = leader(&cache, "key-a");
    old_leader.finish_loaded(Some(serde_json::json!({"stale": true})));
    assert!(matches!(
        old_follower.wait().await,
        SystemConfigValueInflightCompletion::Invalidated
    ));
    assert_eq!(cache.get("key-a"), None);
    assert!(matches!(
        cache.register("key-a"),
        SystemConfigValueLoadRegistration::Follower(_)
    ));
    drop(replacement);
}

#[test]
fn system_config_states_are_independent_and_inflight_is_bounded() {
    let first = SystemConfigValueCacheState::default();
    let second = SystemConfigValueCacheState::default();
    let first_guard = leader(&first, "shared-key");
    let second_guard = leader(&second, "shared-key");
    drop(first_guard);
    drop(second_guard);

    let mut guards = Vec::with_capacity(SYSTEM_CONFIG_VALUE_CACHE_MAX_INFLIGHT);
    for index in 0..SYSTEM_CONFIG_VALUE_CACHE_MAX_INFLIGHT {
        let key = format!("bounded-{index}");
        guards.push(leader(&first, &key));
    }
    assert!(matches!(
        first.register("over-capacity"),
        SystemConfigValueLoadRegistration::Saturated
    ));
    drop(guards);
}

#[test]
fn capacity_full_cancelled_system_config_follower_can_retry() {
    let cache = SystemConfigValueCacheState::default();
    let mut active = Vec::with_capacity(SYSTEM_CONFIG_VALUE_CACHE_MAX_INFLIGHT - 1);
    for index in 0..SYSTEM_CONFIG_VALUE_CACHE_MAX_INFLIGHT - 1 {
        active.push(leader(&cache, &format!("active-{index}")));
    }

    let current = leader(&cache, "retry-key");
    let follower = match cache.register("retry-key") {
        SystemConfigValueLoadRegistration::Follower(state) => state,
        _ => panic!("same-key request should follow at full capacity"),
    };
    assert_eq!(cache.admission.available_permits(), 0);
    assert!(matches!(
        cache.register("over-capacity"),
        SystemConfigValueLoadRegistration::Saturated
    ));

    drop(current);
    assert!(matches!(
        follower.completion.get(),
        Some(SystemConfigValueInflightCompletion::Cancelled)
    ));
    let mut replacement = leader(&cache, "retry-key");
    replacement.finish(SystemConfigValueInflightCompletion::Cancelled);
    assert_eq!(cache.admission.available_permits(), 1);
    drop(active);
}
