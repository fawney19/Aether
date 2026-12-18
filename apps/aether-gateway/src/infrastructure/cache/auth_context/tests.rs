use super::{AuthContextCache, AuthContextInflightRegistration};
use crate::identity::GatewayControlAuthContext;
use crate::GatewayError;
use std::sync::Arc;
use std::time::Duration;

fn context(api_key_id: &str) -> GatewayControlAuthContext {
    GatewayControlAuthContext {
        user_id: "user-1".to_string(),
        api_key_id: api_key_id.to_string(),
        username: None,
        api_key_name: None,
        balance_remaining: None,
        access_allowed: true,
        user_rate_limit: None,
        api_key_rate_limit: None,
        api_key_is_standalone: false,
        admin_bypass_limits: false,
        local_rejection: None,
        allowed_models: None,
        ip_rules: None,
        verified_api_key_hash: None,
    }
}

#[tokio::test]
async fn auth_context_singleflight_notifies_only_matching_key() {
    let cache = AuthContextCache::default();
    let leader_a = match cache.register_inflight("key-a") {
        AuthContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("key-a should register a leader"),
    };
    let leader_b = match cache.register_inflight("key-b") {
        AuthContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("key-b should register a leader"),
    };
    let follower_a = match cache.register_inflight("key-a") {
        AuthContextInflightRegistration::Follower(notified) => notified,
        _ => panic!("second key-a registration should follow"),
    };
    let follower_b = match cache.register_inflight("key-b") {
        AuthContextInflightRegistration::Follower(notified) => notified,
        _ => panic!("second key-b registration should follow"),
    };

    drop(leader_b);
    tokio::time::timeout(Duration::from_millis(100), follower_b.wait())
        .await
        .expect("key-b follower should wake when key-b completes")
        .expect("successful flight should not publish an error");
    assert!(
        tokio::time::timeout(Duration::from_millis(20), follower_a.wait())
            .await
            .is_err(),
        "key-a follower must not wake when unrelated key-b completes"
    );

    drop(leader_a);
    assert!(cache.inflight.lock().unwrap().is_empty());
}

#[test]
fn clear_rejects_publication_from_old_inflight_generation() {
    let cache = AuthContextCache::default();
    let leader = match cache.register_inflight("key-a") {
        AuthContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("key-a should register a leader"),
    };
    let old_generation = leader.generation();

    cache.clear();
    assert!(!leader.generation_is_current());
    assert!(!cache.insert_if_generation(
        "key-a".to_string(),
        context("stale-key"),
        Duration::from_secs(60),
        10,
        &old_generation,
    ));
    assert!(cache.get_fresh("key-a", Duration::from_secs(60)).is_none());
}

#[tokio::test]
async fn invalidate_removes_only_one_key_and_releases_its_followers() {
    let cache = AuthContextCache::default();
    cache.insert(
        "key-a".to_string(),
        context("api-key-a"),
        Duration::from_secs(60),
        10,
    );
    cache.insert(
        "key-b".to_string(),
        context("api-key-b"),
        Duration::from_secs(60),
        10,
    );
    cache.insert(
        "negative:key-a".to_string(),
        context("negative-api-key-a"),
        Duration::from_secs(60),
        10,
    );
    let old_leader = match cache.register_inflight("key-a") {
        AuthContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("key-a should register a leader"),
    };
    let old_generation = old_leader.generation();
    let follower = match cache.register_inflight("key-a") {
        AuthContextInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("second key-a registration should follow"),
    };

    cache.invalidate("key-a");

    tokio::time::timeout(Duration::from_millis(100), follower.wait())
        .await
        .expect("invalidating key-a should release its follower")
        .expect("explicit invalidation should allow a retry");
    assert!(cache.get_fresh("key-a", Duration::from_secs(60)).is_none());
    assert!(cache
        .get_fresh("negative:key-a", Duration::from_secs(60))
        .is_none());
    assert_eq!(
        cache
            .get_fresh("key-b", Duration::from_secs(60))
            .expect("unrelated cache entry should survive")
            .api_key_id,
        "api-key-b"
    );
    assert!(!old_leader.generation_is_current());
    assert!(!cache.insert_if_generation(
        "key-a".to_string(),
        context("stale-key"),
        Duration::from_secs(60),
        10,
        &old_generation,
    ));

    let replacement = match cache.register_inflight("key-a") {
        AuthContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("invalidated key should admit a replacement leader"),
    };
    drop(old_leader);
    assert!(matches!(
        cache.register_inflight("key-a"),
        AuthContextInflightRegistration::Follower(_)
    ));
    drop(replacement);
}

#[tokio::test]
async fn leader_drop_before_follower_first_poll_does_not_lose_wakeup() {
    let cache = AuthContextCache::default();
    let leader = match cache.register_inflight("key-a") {
        AuthContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let follower = match cache.register_inflight("key-a") {
        AuthContextInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("second registration should follow"),
    };

    drop(leader);
    tokio::time::timeout(Duration::from_millis(100), follower.wait())
        .await
        .expect("completion before first poll must release the follower")
        .expect("successful flight should not publish an error");
}

#[tokio::test]
async fn flight_failure_is_shared_and_cannot_remove_replacement() {
    let cache = AuthContextCache::default();
    cache.insert(
        "key-a".to_string(),
        context("stale-key"),
        Duration::from_secs(60),
        10,
    );
    let old_leader = match cache.register_inflight("key-a") {
        AuthContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let follower = match cache.register_inflight("key-a") {
        AuthContextInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("second registration should follow"),
    };

    old_leader.fail(GatewayError::Internal(
        "forced auth load failure".to_string(),
    ));
    let error = tokio::time::timeout(Duration::from_millis(100), follower.wait())
        .await
        .expect("failed flight should release its follower")
        .expect_err("follower should observe the leader error");
    assert_eq!(error.into_message(), "forced auth load failure");
    assert!(cache.get_fresh("key-a", Duration::from_secs(60)).is_none());

    let replacement = match cache.register_inflight("key-a") {
        AuthContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("failed flight should allow a replacement"),
    };
    drop(old_leader);
    assert!(matches!(
        cache.register_inflight("key-a"),
        AuthContextInflightRegistration::Follower(_)
    ));
    drop(replacement);
}

#[tokio::test]
async fn invalidation_wins_over_detached_leader_failure() {
    let cache = AuthContextCache::default();
    let old_leader = match cache.register_inflight("key-a") {
        AuthContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let follower = match cache.register_inflight("key-a") {
        AuthContextInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("second registration should follow"),
    };

    cache.invalidate("key-a");
    old_leader.fail(GatewayError::Internal(
        "superseded auth load failure".to_string(),
    ));
    follower
        .wait()
        .await
        .expect("invalidation should keep the detached flight retryable");
}

#[test]
fn owned_refresh_allows_only_one_leader_per_key() {
    let cache = Arc::new(AuthContextCache::default());
    let leader = cache
        .try_register_owned_leader("key-a")
        .expect("first refresh should lead");
    assert!(cache.try_register_owned_leader("key-a").is_none());
    assert!(cache.try_register_owned_leader("key-b").is_some());

    drop(leader);
    assert!(cache.try_register_owned_leader("key-a").is_some());
}

#[test]
fn clear_rejects_owned_refresh_publication_and_preserves_replacement() {
    let cache = Arc::new(AuthContextCache::default());
    let old_leader = cache
        .try_register_owned_leader("key-a")
        .expect("first refresh should lead");
    let old_generation = old_leader.generation();

    cache.clear();
    let replacement = cache
        .try_register_owned_leader("key-a")
        .expect("clear should allow a replacement refresh");
    assert!(!old_leader.generation_is_current());
    assert!(!cache.insert_if_generation(
        "key-a".to_string(),
        context("stale-key"),
        Duration::from_secs(60),
        10,
        &old_generation,
    ));

    drop(old_leader);
    assert!(cache.try_register_owned_leader("key-a").is_none());
    drop(replacement);
    assert!(cache.try_register_owned_leader("key-a").is_some());
}

#[tokio::test]
async fn cancelled_owned_refresh_wakes_waiters_and_allows_retry() {
    let cache = Arc::new(AuthContextCache::default());
    let guard = cache
        .try_register_owned_leader("key-a")
        .expect("first refresh should lead");
    let task = tokio::spawn(async move {
        let _guard = guard;
        std::future::pending::<()>().await;
    });
    let follower = match cache.register_inflight("key-a") {
        AuthContextInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("hard miss should follow the background refresh"),
    };

    task.abort();
    let _ = task.await;
    tokio::time::timeout(Duration::from_millis(100), follower.wait())
        .await
        .expect("cancellation must release existing waiters")
        .expect("cancellation should allow a retry");
    assert!(cache.try_register_owned_leader("key-a").is_some());
}
