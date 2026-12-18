use super::AppState;

#[test]
fn scheduler_affinity_epoch_blocks_stale_rewarm_after_invalidation() {
    let state = AppState::new().expect("app state should build");
    let cache_key = "scheduler_affinity:api-key-1:openai:chat:gpt-5";
    let ttl = std::time::Duration::from_secs(300);
    let first_target = crate::infrastructure::cache::SchedulerAffinityTarget {
        provider_id: "provider-old".to_string(),
        endpoint_id: "endpoint-old".to_string(),
        key_id: "key-old".to_string(),
    };
    let next_target = crate::infrastructure::cache::SchedulerAffinityTarget {
        provider_id: "provider-new".to_string(),
        endpoint_id: "endpoint-new".to_string(),
        key_id: "key-new".to_string(),
    };
    let initial_epoch = state.scheduler_affinity_epoch();

    assert!(state.remember_scheduler_affinity_target_for_epoch(
        cache_key,
        first_target.clone(),
        ttl,
        16,
        Some(initial_epoch),
    ));
    assert_eq!(
        state.read_scheduler_affinity_target(cache_key, ttl),
        Some(first_target)
    );

    let next_epoch = state.invalidate_scheduler_affinity_cache();

    assert!(!state.remember_scheduler_affinity_target_for_epoch(
        cache_key,
        next_target.clone(),
        ttl,
        16,
        Some(initial_epoch),
    ));
    assert_eq!(state.read_scheduler_affinity_target(cache_key, ttl), None);

    assert!(state.remember_scheduler_affinity_target_for_epoch(
        cache_key,
        next_target.clone(),
        ttl,
        16,
        Some(next_epoch),
    ));
    assert_eq!(
        state.read_scheduler_affinity_target(cache_key, ttl),
        Some(next_target)
    );
}
