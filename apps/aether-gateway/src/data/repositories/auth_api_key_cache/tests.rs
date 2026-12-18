use super::*;
use aether_data_runtime::repository::auth::InMemoryAuthApiKeySnapshotRepository;

fn sample_snapshot(api_key_id: &str, user_id: &str) -> StoredAuthApiKeySnapshot {
    StoredAuthApiKeySnapshot::new(
        user_id.to_string(),
        "alice".to_string(),
        Some("alice@example.com".to_string()),
        "user".to_string(),
        "local".to_string(),
        true,
        false,
        Some(serde_json::json!(["openai"])),
        Some(serde_json::json!(["openai:chat"])),
        Some(serde_json::json!(["gpt-4.1"])),
        api_key_id.to_string(),
        Some("default".to_string()),
        true,
        false,
        false,
        Some(60),
        Some(5),
        Some(200),
        Some(serde_json::json!(["openai"])),
        Some(serde_json::json!(["openai:chat"])),
        Some(serde_json::json!(["gpt-4.1"])),
    )
    .expect("snapshot should build")
}

#[tokio::test]
async fn concurrent_same_key_loads_once_and_reuses_cached_snapshot() {
    let inner = Arc::new(
        InMemoryAuthApiKeySnapshotRepository::seed([(None, sample_snapshot("key-a", "user-a"))])
            .with_lookup_delay_for_tests(Duration::from_millis(25)),
    );
    let repository = Arc::new(CachedAuthApiKeyReadRepository::new(inner.clone()));
    let mut tasks = Vec::new();

    for _ in 0..32 {
        let repository = Arc::clone(&repository);
        tasks.push(tokio::spawn(async move {
            repository
                .find_api_key_snapshot(AuthApiKeyLookupKey::ApiKeyId("key-a"))
                .await
                .expect("cached lookup should succeed")
                .expect("snapshot should exist")
        }));
    }

    for task in tasks {
        assert_eq!(
            task.await.expect("lookup task should join").api_key_id,
            "key-a"
        );
    }
    assert_eq!(inner.snapshot_lookup_count("key-a"), 1);
    assert!(repository
        .inflight
        .lock()
        .expect("inflight lock should not be poisoned")
        .is_empty());
}

#[tokio::test]
async fn different_keys_use_independent_inflight_notifications() {
    let inner = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed([]));
    let repository = CachedAuthApiKeyReadRepository::new(inner);
    let key_a = AuthApiKeySnapshotCacheKey::ApiKeyId("key-a".to_string());
    let key_b = AuthApiKeySnapshotCacheKey::ApiKeyId("key-b".to_string());

    let leader_a = repository.register_inflight(&key_a);
    let follower_a = repository.register_inflight(&key_a);
    let leader_b = repository.register_inflight(&key_b);

    assert!(matches!(
        leader_a,
        AuthApiKeyInflightRegistration::Leader(_)
    ));
    assert!(matches!(
        follower_a,
        AuthApiKeyInflightRegistration::Follower(_)
    ));
    assert!(matches!(
        leader_b,
        AuthApiKeyInflightRegistration::Leader(_)
    ));
}

#[tokio::test]
async fn cancelled_leader_releases_inflight_key() {
    let inner = Arc::new(
        InMemoryAuthApiKeySnapshotRepository::seed([])
            .with_lookup_delay_for_tests(Duration::from_secs(30)),
    );
    let repository = Arc::new(CachedAuthApiKeyReadRepository::new(inner));
    let lookup_repository = Arc::clone(&repository);
    let task = tokio::spawn(async move {
        lookup_repository
            .find_api_key_snapshot(AuthApiKeyLookupKey::ApiKeyId("cancelled-key"))
            .await
    });

    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if repository
                .inflight
                .lock()
                .expect("inflight lock should not be poisoned")
                .contains_key(&AuthApiKeySnapshotCacheKey::ApiKeyId(
                    "cancelled-key".to_string(),
                ))
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("lookup should register its inflight key");

    task.abort();
    let _ = task.await;
    assert!(repository
        .inflight
        .lock()
        .expect("inflight lock should not be poisoned")
        .is_empty());
}

#[tokio::test]
async fn follower_observes_completion_before_first_poll() {
    let inner = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed([]));
    let repository = CachedAuthApiKeyReadRepository::new(inner);
    let key = AuthApiKeySnapshotCacheKey::ApiKeyId("key-a".to_string());
    let leader = match repository.register_inflight(&key) {
        AuthApiKeyInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let follower = match repository.register_inflight(&key) {
        AuthApiKeyInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("second registration should follow"),
    };

    // Complete before the OwnedNotified is polled. A bare notify_waiters()
    // broadcast would be lost in this ordering.
    drop(leader);
    tokio::time::timeout(Duration::from_millis(100), follower.wait())
        .await
        .expect("completed follower must not miss the broadcast")
        .expect("successful flight should not publish an error");
}

#[tokio::test]
async fn failed_flight_shares_error_and_preserves_replacement() {
    let inner = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed([]));
    let repository = CachedAuthApiKeyReadRepository::new(inner);
    let key = AuthApiKeySnapshotCacheKey::ApiKeyId("key-a".to_string());
    let old_leader = match repository.register_inflight(&key) {
        AuthApiKeyInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let follower = match repository.register_inflight(&key) {
        AuthApiKeyInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("second registration should follow"),
    };

    old_leader.fail(DataLayerError::Sql(
        "forced auth snapshot load failure".to_string(),
    ));
    let error = tokio::time::timeout(Duration::from_millis(100), follower.wait())
        .await
        .expect("failed flight should release its follower")
        .expect_err("follower should observe the leader error");
    assert_eq!(
        error.to_string(),
        "sql error: forced auth snapshot load failure"
    );

    let replacement = match repository.register_inflight(&key) {
        AuthApiKeyInflightRegistration::Leader(guard) => guard,
        _ => panic!("failed flight should allow a replacement"),
    };
    drop(old_leader);
    assert!(matches!(
        repository.register_inflight(&key),
        AuthApiKeyInflightRegistration::Follower(_)
    ));
    drop(replacement);
}

#[tokio::test]
async fn strong_read_bypasses_a_fresh_cached_allow_snapshot() {
    let inner = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed([(
        None,
        sample_snapshot("key-a", "user-a"),
    )]));
    let repository = CachedAuthApiKeyReadRepository::new(inner.clone());
    let lookup = AuthApiKeyLookupKey::UserApiKeyIds {
        user_id: "user-a",
        api_key_id: "key-a",
    };

    let cached = repository
        .find_api_key_snapshot(lookup)
        .await
        .expect("initial lookup should succeed")
        .expect("snapshot should exist");
    assert!(!cached.api_key_is_locked);
    assert!(inner
        .set_user_api_key_locked("user-a", "key-a", true)
        .await
        .expect("cross-node lock should succeed"));

    let still_cached = repository
        .find_api_key_snapshot(lookup)
        .await
        .expect("cached lookup should succeed")
        .expect("snapshot should exist");
    assert!(!still_cached.api_key_is_locked);

    let strong = AUTH_API_KEY_READ_CACHE_BYPASS
        .scope((), repository.find_api_key_snapshot(lookup))
        .await
        .expect("strong lookup should succeed")
        .expect("snapshot should exist");
    assert!(strong.api_key_is_locked);
    assert_eq!(inner.snapshot_lookup_count("key-a"), 2);
}

#[test]
fn clear_cache_rejects_old_leader_publication() {
    let inner = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed([]));
    let repository = CachedAuthApiKeyReadRepository::new(inner);
    let key = AuthApiKeySnapshotCacheKey::ApiKeyId("key-a".to_string());
    let leader = match repository.register_inflight(&key) {
        AuthApiKeyInflightRegistration::Leader(guard) => guard,
        _ => panic!("key-a should register a leader"),
    };
    let old_generation = leader.generation;

    repository.clear_cache();
    repository.insert_if_generation(
        key.clone(),
        Some(sample_snapshot("stale-key", "user-a")),
        old_generation,
    );
    assert!(repository
        .snapshots
        .get_fresh(&key, AUTH_API_KEY_SNAPSHOT_CACHE_TTL)
        .is_none());
}
