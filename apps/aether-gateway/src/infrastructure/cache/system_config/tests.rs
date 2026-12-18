use super::{SystemConfigCache, SystemConfigInflightRegistration};
use crate::GatewayError;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn singleflight_notifies_only_followers_for_the_matching_key() {
    let cache = SystemConfigCache::default();
    let leader_a = match cache.register_load("key-a") {
        SystemConfigInflightRegistration::Leader(guard) => guard,
        _ => panic!("key-a should register a leader"),
    };
    let leader_b = match cache.register_load("key-b") {
        SystemConfigInflightRegistration::Leader(guard) => guard,
        _ => panic!("key-b should register a leader"),
    };
    let follower_a = match cache.register_load("key-a") {
        SystemConfigInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("second key-a registration should follow"),
    };
    let follower_b = match cache.register_load("key-b") {
        SystemConfigInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("second key-b registration should follow"),
    };

    drop(leader_b);
    tokio::time::timeout(Duration::from_millis(100), follower_b.wait())
        .await
        .expect("key-b follower should wake when key-b completes")
        .expect("successful load should not publish an error");
    assert!(
        tokio::time::timeout(Duration::from_millis(20), follower_a.wait())
            .await
            .is_err(),
        "key-a follower must not wake for unrelated key-b"
    );

    drop(leader_a);
    assert!(cache.inflight.lock().unwrap().is_empty());
}

#[tokio::test]
async fn leader_completion_before_follower_poll_does_not_lose_wakeup() {
    let cache = SystemConfigCache::default();
    let leader = match cache.register_load("key-a") {
        SystemConfigInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let follower = match cache.register_load("key-a") {
        SystemConfigInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("second registration should follow"),
    };

    drop(leader);
    tokio::time::timeout(Duration::from_millis(100), follower.wait())
        .await
        .expect("completion before first poll must release the follower")
        .expect("successful load should not publish an error");
}

#[tokio::test]
async fn failed_load_is_shared_and_old_guard_preserves_replacement() {
    let cache = SystemConfigCache::default();
    let old_leader = match cache.register_load("key-a") {
        SystemConfigInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let follower = match cache.register_load("key-a") {
        SystemConfigInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("second registration should follow"),
    };

    old_leader.fail(GatewayError::Internal(
        "forced system config load failure".to_string(),
    ));
    let error = tokio::time::timeout(Duration::from_millis(100), follower.wait())
        .await
        .expect("failed load should release its follower")
        .expect_err("follower should observe the leader error");
    assert_eq!(error.into_message(), "forced system config load failure");

    let replacement = match cache.register_load("key-a") {
        SystemConfigInflightRegistration::Leader(guard) => guard,
        _ => panic!("failed load should allow a replacement"),
    };
    drop(old_leader);
    assert!(matches!(
        cache.register_load("key-a"),
        SystemConfigInflightRegistration::Follower(_)
    ));
    drop(replacement);
}

#[tokio::test]
async fn application_write_wins_over_detached_load_failure() {
    let cache = SystemConfigCache::default();
    let old_leader = match cache.register_load("key-a") {
        SystemConfigInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let follower = match cache.register_load("key-a") {
        SystemConfigInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("second registration should follow"),
    };

    cache.insert(
        "key-a".to_string(),
        Some(json!("written")),
        Duration::from_secs(60),
    );
    old_leader.fail(GatewayError::Internal(
        "superseded system config load failure".to_string(),
    ));
    follower
        .wait()
        .await
        .expect("detached followers should observe the application write");
    assert_eq!(
        cache
            .get_with_age("key-a", Duration::from_secs(60))
            .map(|(value, _)| value),
        Some(Some(json!("written")))
    );
}

#[test]
fn clear_rejects_old_publication_and_old_guard_preserves_replacement() {
    let cache = SystemConfigCache::default();
    let old_leader = match cache.register_load("key-a") {
        SystemConfigInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let old_generation = old_leader.generation();

    cache.clear();
    let replacement = match cache.register_load("key-a") {
        SystemConfigInflightRegistration::Leader(guard) => guard,
        _ => panic!("clear should allow an immediate replacement"),
    };
    assert!(!cache.insert_if_generation(
        "key-a".to_string(),
        Some(json!("stale")),
        Duration::from_secs(60),
        old_generation,
    ));

    drop(old_leader);
    assert!(matches!(
        cache.register_load("key-a"),
        SystemConfigInflightRegistration::Follower(_)
    ));
    drop(replacement);
    assert!(matches!(
        cache.register_load("key-a"),
        SystemConfigInflightRegistration::Leader(_)
    ));
}

#[test]
fn owned_refresh_allows_only_one_leader_per_key() {
    let cache = Arc::new(SystemConfigCache::default());
    let leader = cache
        .try_register_owned_leader("key-a")
        .expect("first refresh should lead");
    assert!(cache.try_register_owned_leader("key-a").is_none());
    assert!(cache.try_register_owned_leader("key-b").is_some());

    drop(leader);
    assert!(cache.try_register_owned_leader("key-a").is_some());
}

#[test]
fn application_write_rejects_an_older_refresh() {
    let cache = SystemConfigCache::default();
    let old_leader = match cache.register_load("key-a") {
        SystemConfigInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let old_generation = old_leader.generation();

    cache.insert(
        "key-a".to_string(),
        Some(json!("written")),
        Duration::from_secs(60),
    );
    assert!(!cache.insert_if_generation(
        "key-a".to_string(),
        Some(json!("old-refresh")),
        Duration::from_secs(60),
        old_generation,
    ));
    assert_eq!(
        cache
            .get_with_age("key-a", Duration::from_secs(60))
            .map(|(value, _)| value),
        Some(Some(json!("written")))
    );
}
