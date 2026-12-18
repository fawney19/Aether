use super::{CacheInflightRegistration, CacheLoadObserver, CacheSingleflight, ValueCache};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn record_max(max_seen: &AtomicUsize, value: usize) {
    let mut current = max_seen.load(Ordering::Acquire);
    while value > current {
        match max_seen.compare_exchange(current, value, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => break,
            Err(next) => current = next,
        }
    }
}

#[tokio::test]
async fn cache_singleflight_notifies_only_followers_for_completed_key() {
    let singleflight = CacheSingleflight::<String>::default();
    let leader_a = match singleflight.register(&"key-a".to_string()) {
        CacheInflightRegistration::Leader(guard) => guard,
        _ => panic!("key-a should register a leader"),
    };
    let leader_b = match singleflight.register(&"key-b".to_string()) {
        CacheInflightRegistration::Leader(guard) => guard,
        _ => panic!("key-b should register a leader"),
    };
    let follower_a = match singleflight.register(&"key-a".to_string()) {
        CacheInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("second key-a registration should follow"),
    };
    let follower_b = match singleflight.register(&"key-b".to_string()) {
        CacheInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("second key-b registration should follow"),
    };

    drop(leader_b);
    tokio::time::timeout(Duration::from_millis(100), follower_b.wait::<()>())
        .await
        .expect("key-b follower should wake when key-b completes")
        .expect("successful flight should not publish an error");
    assert!(
        tokio::time::timeout(Duration::from_millis(20), follower_a.wait::<()>())
            .await
            .is_err(),
        "key-a follower must not wake when unrelated key-b completes"
    );

    drop(leader_a);
    assert!(singleflight.inflight.lock().unwrap().is_empty());
}

#[tokio::test]
async fn cache_singleflight_leader_drop_before_follower_first_poll_does_not_lose_wakeup() {
    let singleflight = CacheSingleflight::<String>::default();
    let key = "before-first-poll".to_string();
    let leader = match singleflight.register(&key) {
        CacheInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let follower = match singleflight.register(&key) {
        CacheInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("second registration should follow"),
    };

    // Drop before the waiter future is ever polled, as happens when a
    // loader completes between registration and task scheduling.
    drop(leader);
    tokio::time::timeout(Duration::from_millis(100), follower.wait::<()>())
        .await
        .expect("completion before first poll must still release the follower")
        .expect("successful flight should not publish an error");
}

#[tokio::test]
async fn cache_singleflight_leader_drop_broadcasts_to_all_followers() {
    const FOLLOWER_COUNT: usize = 2_048;

    let singleflight = CacheSingleflight::<String>::default();
    let key = "broadcast".to_string();
    let leader = match singleflight.register(&key) {
        CacheInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let mut followers = Vec::with_capacity(FOLLOWER_COUNT);
    for _ in 0..FOLLOWER_COUNT {
        let waiter = match singleflight.register(&key) {
            CacheInflightRegistration::Follower(waiter) => waiter,
            _ => panic!("concurrent registration should follow"),
        };
        followers.push(tokio::spawn(waiter.wait::<()>()));
    }

    tokio::task::yield_now().await;
    drop(leader);
    tokio::time::timeout(Duration::from_secs(2), async {
        for follower in followers {
            follower
                .await
                .expect("follower task should join")
                .expect("successful flight should not publish an error");
        }
    })
    .await
    .expect("one completion should broadcast to every follower");
    assert!(singleflight.inflight.lock().unwrap().is_empty());
}

#[tokio::test]
async fn cache_singleflight_clear_wakes_old_followers_without_removing_replacement() {
    let singleflight = CacheSingleflight::<String>::default();
    let key = "clear-replacement".to_string();
    let old_generation = singleflight.generation();
    let old_leader = match singleflight.register(&key) {
        CacheInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let old_follower = match singleflight.register(&key) {
        CacheInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("second registration should follow"),
    };

    singleflight.clear();
    assert_ne!(singleflight.generation(), old_generation);
    let replacement_leader = match singleflight.register(&key) {
        CacheInflightRegistration::Leader(guard) => guard,
        _ => panic!("clear should allow a replacement leader"),
    };
    let replacement_follower = match singleflight.register(&key) {
        CacheInflightRegistration::Follower(waiter) => waiter,
        _ => panic!("registration behind replacement should follow"),
    };

    drop(old_leader);
    assert_eq!(singleflight.inflight.lock().unwrap().len(), 1);
    tokio::time::timeout(Duration::from_millis(100), old_follower.wait::<()>())
        .await
        .expect("clear should wake followers of the invalidated flight")
        .expect("cache clear should allow an immediate retry");

    drop(replacement_leader);
    tokio::time::timeout(
        Duration::from_millis(100),
        replacement_follower.wait::<()>(),
    )
    .await
    .expect("old guard drop must not remove or strand the replacement flight")
    .expect("successful replacement should not publish an error");
    assert!(singleflight.inflight.lock().unwrap().is_empty());
}

#[tokio::test]
async fn value_cache_coalesces_concurrent_loads_for_same_key() {
    let cache = Arc::new(ValueCache::<String, u64>::default());
    let calls = Arc::new(AtomicUsize::new(0));
    let mut tasks = Vec::new();

    for _ in 0..16 {
        let cache = Arc::clone(&cache);
        let calls = Arc::clone(&calls);
        tasks.push(tokio::spawn(async move {
            cache
                .get_or_load::<(), _, _>(
                    "same-key".to_string(),
                    Duration::from_secs(60),
                    || async {
                        calls.fetch_add(1, Ordering::AcqRel);
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        Ok(Some(42))
                    },
                )
                .await
                .unwrap()
        }));
    }

    for task in tasks {
        assert_eq!(task.await.unwrap(), Some(42));
    }
    assert_eq!(calls.load(Ordering::Acquire), 1);
}

#[tokio::test]
async fn value_cache_coalesces_early_expiry_without_invalidating_other_users() {
    let cache = ValueCache::<u32, u64>::default();
    let calls = AtomicUsize::new(0);
    let ttl = Duration::from_secs(60);
    cache.insert(1, Some(10), ttl);
    let other = cache.get_or_load(2, ttl, || async {
        tokio::task::yield_now().await;
        Ok::<_, ()>(Some(100))
    });
    let refresh = || {
        cache.get_or_load_if(
            1,
            ttl,
            |until| *until > 10,
            || async {
                calls.fetch_add(1, Ordering::AcqRel);
                tokio::task::yield_now().await;
                Ok::<_, ()>(Some(20))
            },
        )
    };
    let (unrelated, results) =
        tokio::join!(biased; other, futures_util::future::join_all((0..64).map(|_| refresh())));
    assert_eq!(unrelated.unwrap(), Some(100));
    assert!(results.into_iter().all(|result| result == Ok(Some(20))));
    assert_eq!(calls.load(Ordering::Acquire), 1);
    assert_eq!(cache.get(&2, ttl), Some(Some(100)));
    assert_eq!(cache.get(&1, ttl), Some(Some(20)));
}

#[tokio::test]
async fn value_cache_shares_leader_failure_without_follower_reload() {
    let cache = Arc::new(ValueCache::<String, u64>::default());
    let calls = Arc::new(AtomicUsize::new(0));
    let leader_started = Arc::new(tokio::sync::Notify::new());
    let leader_release = Arc::new(tokio::sync::Notify::new());

    let leader_cache = Arc::clone(&cache);
    let leader_calls = Arc::clone(&calls);
    let started = Arc::clone(&leader_started);
    let release = Arc::clone(&leader_release);
    let leader = tokio::spawn(async move {
        leader_cache
            .get_or_load::<String, _, _>("failed-key".to_string(), Duration::from_secs(60), || {
                let leader_calls = Arc::clone(&leader_calls);
                let started = Arc::clone(&started);
                let release = Arc::clone(&release);
                async move {
                    leader_calls.fetch_add(1, Ordering::AcqRel);
                    started.notify_one();
                    release.notified().await;
                    Err("forced cache load failure".to_string())
                }
            })
            .await
    });
    tokio::time::timeout(Duration::from_secs(1), leader_started.notified())
        .await
        .expect("leader load should start");

    let follower_cache = Arc::clone(&cache);
    let follower_calls = Arc::clone(&calls);
    let follower = tokio::spawn(async move {
        follower_cache
            .get_or_load::<String, _, _>("failed-key".to_string(), Duration::from_secs(60), || {
                let follower_calls = Arc::clone(&follower_calls);
                async move {
                    follower_calls.fetch_add(1, Ordering::AcqRel);
                    Err("follower loader must not run".to_string())
                }
            })
            .await
    });
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let follower_registered = cache
                .singleflight
                .inflight
                .lock()
                .ok()
                .and_then(|inflight| inflight.values().next().cloned())
                .is_some_and(|state| Arc::strong_count(&state) >= 4);
            if follower_registered {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("follower should register behind the failed leader");

    leader_release.notify_one();
    assert_eq!(
        leader
            .await
            .expect("leader task should join")
            .expect_err("leader should return the injected failure"),
        "forced cache load failure"
    );
    assert_eq!(
        follower
            .await
            .expect("follower task should join")
            .expect_err("follower should receive the leader failure"),
        "forced cache load failure"
    );
    assert_eq!(calls.load(Ordering::Acquire), 1);
}

#[tokio::test]
async fn value_cache_loads_different_keys_without_global_blocking() {
    let cache = Arc::new(ValueCache::<String, u64>::default());
    let calls = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let max_active = Arc::new(AtomicUsize::new(0));
    let mut tasks = Vec::new();

    for (key, value) in [("key-a", 1_u64), ("key-b", 2_u64)] {
        let cache = Arc::clone(&cache);
        let calls = Arc::clone(&calls);
        let active = Arc::clone(&active);
        let max_active = Arc::clone(&max_active);
        tasks.push(tokio::spawn(async move {
            cache
                .get_or_load::<(), _, _>(key.to_string(), Duration::from_secs(60), || {
                    let calls = Arc::clone(&calls);
                    let active = Arc::clone(&active);
                    let max_active = Arc::clone(&max_active);
                    async move {
                        calls.fetch_add(1, Ordering::AcqRel);
                        let current = active.fetch_add(1, Ordering::AcqRel) + 1;
                        record_max(&max_active, current);
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        active.fetch_sub(1, Ordering::AcqRel);
                        Ok(Some(value))
                    }
                })
                .await
                .unwrap()
        }));
    }

    let mut results = Vec::new();
    for task in tasks {
        results.push(task.await.unwrap());
    }
    results.sort_unstable();

    assert_eq!(results, vec![Some(1), Some(2)]);
    assert_eq!(calls.load(Ordering::Acquire), 2);
    assert_eq!(max_active.load(Ordering::Acquire), 2);
}

#[tokio::test]
async fn value_cache_legacy_stale_lookup_returns_without_invoking_loader() {
    let cache = Arc::new(ValueCache::<String, u64>::default());
    let key = "hot-key".to_string();
    let calls = Arc::new(AtomicUsize::new(0));
    cache.insert(key.clone(), Some(1), Duration::from_millis(10));
    tokio::time::sleep(Duration::from_millis(20)).await;

    let first_cache = Arc::clone(&cache);
    let first_key = key.clone();
    let first_calls = Arc::clone(&calls);
    let first = tokio::spawn(async move {
        first_cache
            .get_or_load_once_stale_while_refreshing::<(), _, _>(
                first_key,
                Duration::from_millis(10),
                Duration::from_secs(1),
                || async move {
                    first_calls.fetch_add(1, Ordering::AcqRel);
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    Ok(Some(2))
                },
                CacheLoadObserver::default(),
            )
            .await
    });

    let follower_cache = Arc::clone(&cache);
    let follower_calls = Arc::clone(&calls);
    let follower = tokio::spawn(async move {
        follower_cache
            .get_or_load_once_stale_while_refreshing::<(), _, _>(
                key,
                Duration::from_millis(10),
                Duration::from_secs(1),
                || async move {
                    follower_calls.fetch_add(1, Ordering::AcqRel);
                    Ok(Some(3))
                },
                CacheLoadObserver::default(),
            )
            .await
    });

    assert_eq!(first.await.unwrap().unwrap(), Some(1));
    assert_eq!(follower.await.unwrap().unwrap(), Some(1));
    assert_eq!(calls.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn value_cache_stale_revalidation_returns_immediately_and_refreshes_in_background() {
    let cache = Arc::new(ValueCache::<String, u64>::default());
    let key = "revalidate-key".to_string();
    let ttl = Duration::from_millis(5);
    let stale_ttl = Duration::from_secs(1);
    let cold_calls = Arc::new(AtomicUsize::new(0));
    let refresh_started = Arc::new(tokio::sync::Notify::new());
    let refresh_release = Arc::new(tokio::sync::Notify::new());

    cache.insert(key.clone(), Some(1), stale_ttl);
    tokio::time::sleep(Duration::from_millis(15)).await;

    let cold_calls_for_load = Arc::clone(&cold_calls);
    let refresh_started_for_load = Arc::clone(&refresh_started);
    let refresh_release_for_load = Arc::clone(&refresh_release);
    let result = tokio::time::timeout(
        Duration::from_millis(100),
        cache.get_or_load_once_stale_while_revalidating::<(), _, _, _, _>(
            key.clone(),
            ttl,
            stale_ttl,
            || async move {
                cold_calls_for_load.fetch_add(1, Ordering::AcqRel);
                Ok(Some(99))
            },
            move || async move {
                refresh_started_for_load.notify_one();
                refresh_release_for_load.notified().await;
                Ok(Some(2))
            },
            CacheLoadObserver::default(),
        ),
    )
    .await
    .expect("stale request should not wait for background refresh")
    .expect("stale lookup should succeed");

    assert_eq!(result, Some(1));
    assert_eq!(cold_calls.load(Ordering::Acquire), 0);
    tokio::time::timeout(Duration::from_secs(1), refresh_started.notified())
        .await
        .expect("background refresh should start");

    refresh_release.notify_one();
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if cache.get(&key, stale_ttl) == Some(Some(2)) {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("background refresh should publish the new value");
}

#[tokio::test]
async fn value_cache_fresh_hit_does_not_build_background_refresh_future() {
    let cache = Arc::new(ValueCache::<String, u64>::default());
    let key = "fresh-lazy-refresh-key".to_string();
    let refresh_factory_calls = AtomicUsize::new(0);
    cache.insert(key.clone(), Some(1), Duration::from_secs(60));

    let result = cache
        .get_or_load_once_stale_while_revalidating::<(), _, _, _, _>(
            key,
            Duration::from_secs(30),
            Duration::from_secs(60),
            || async { panic!("cold loader must not run for a fresh hit") },
            || {
                refresh_factory_calls.fetch_add(1, Ordering::AcqRel);
                async { Ok(Some(2)) }
            },
            CacheLoadObserver::default(),
        )
        .await
        .expect("fresh lookup should succeed");

    assert_eq!(result, Some(1));
    assert_eq!(refresh_factory_calls.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn value_cache_stale_revalidation_starts_only_one_refresh_per_key() {
    let cache = Arc::new(ValueCache::<String, u64>::default());
    let key = "single-refresh-key".to_string();
    let ttl = Duration::from_millis(5);
    let stale_ttl = Duration::from_secs(1);
    let refresh_calls = Arc::new(AtomicUsize::new(0));
    let refresh_started = Arc::new(tokio::sync::Notify::new());
    let refresh_release = Arc::new(tokio::sync::Notify::new());

    cache.insert(key.clone(), Some(1), stale_ttl);
    tokio::time::sleep(Duration::from_millis(15)).await;

    let first_calls = Arc::clone(&refresh_calls);
    let first_started = Arc::clone(&refresh_started);
    let first_release = Arc::clone(&refresh_release);
    assert_eq!(
        cache
            .get_or_load_once_stale_while_revalidating::<(), _, _, _, _>(
                key.clone(),
                ttl,
                stale_ttl,
                || async { panic!("cold loader must not run for a stale hit") },
                move || async move {
                    first_calls.fetch_add(1, Ordering::AcqRel);
                    first_started.notify_one();
                    first_release.notified().await;
                    Ok(Some(2))
                },
                CacheLoadObserver::default(),
            )
            .await
            .unwrap(),
        Some(1)
    );
    tokio::time::timeout(Duration::from_secs(1), refresh_started.notified())
        .await
        .expect("first refresh should start");

    for _ in 0..32 {
        let calls = Arc::clone(&refresh_calls);
        assert_eq!(
            cache
                .get_or_load_once_stale_while_revalidating::<(), _, _, _, _>(
                    key.clone(),
                    ttl,
                    stale_ttl,
                    || async { panic!("cold loader must not run for a stale hit") },
                    move || async move {
                        calls.fetch_add(1, Ordering::AcqRel);
                        Ok(Some(3))
                    },
                    CacheLoadObserver::default(),
                )
                .await
                .unwrap(),
            Some(1)
        );
    }
    assert_eq!(refresh_calls.load(Ordering::Acquire), 1);

    refresh_release.notify_one();
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if cache.get(&key, stale_ttl) == Some(Some(2)) {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the single refresh should publish");
}

#[tokio::test]
async fn value_cache_clear_rejects_old_stale_revalidation_result() {
    let cache = Arc::new(ValueCache::<String, u64>::default());
    let key = "revalidate-generation-key".to_string();
    let ttl = Duration::from_millis(5);
    let stale_ttl = Duration::from_secs(1);
    let refresh_started = Arc::new(tokio::sync::Notify::new());
    let refresh_release = Arc::new(tokio::sync::Notify::new());

    cache.insert(key.clone(), Some(1), stale_ttl);
    tokio::time::sleep(Duration::from_millis(15)).await;

    let started = Arc::clone(&refresh_started);
    let release = Arc::clone(&refresh_release);
    assert_eq!(
        cache
            .get_or_load_once_stale_while_revalidating::<(), _, _, _, _>(
                key.clone(),
                ttl,
                stale_ttl,
                || async { panic!("cold loader must not run for a stale hit") },
                move || async move {
                    started.notify_one();
                    release.notified().await;
                    Ok(Some(2))
                },
                CacheLoadObserver::default(),
            )
            .await
            .unwrap(),
        Some(1)
    );
    tokio::time::timeout(Duration::from_secs(1), refresh_started.notified())
        .await
        .expect("refresh should start before clear");

    cache.clear();
    cache.insert(key.clone(), Some(3), stale_ttl);
    refresh_release.notify_one();

    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if Arc::strong_count(&cache.singleflight) == 1 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("background refresh should finish");
    assert_eq!(cache.get(&key, stale_ttl), Some(Some(3)));
}

#[tokio::test]
async fn value_cache_cold_stale_followers_do_not_reload_after_fresh_ttl() {
    let cache = Arc::new(ValueCache::<String, u64>::default());
    let key = "cold-hot-key".to_string();
    let calls = Arc::new(AtomicUsize::new(0));

    let leader_cache = Arc::clone(&cache);
    let leader_key = key.clone();
    let leader_calls = Arc::clone(&calls);
    let leader = tokio::spawn(async move {
        leader_cache
            .get_or_load_once_stale_while_refreshing::<(), _, _>(
                leader_key,
                Duration::from_millis(10),
                Duration::from_secs(1),
                || async move {
                    leader_calls.fetch_add(1, Ordering::AcqRel);
                    Ok(Some(1))
                },
                CacheLoadObserver::default(),
            )
            .await
    });
    assert_eq!(leader.await.unwrap().unwrap(), Some(1));
    tokio::time::sleep(Duration::from_millis(25)).await;

    let follower_started = Instant::now();
    let follower_cache = Arc::clone(&cache);
    let follower_calls = Arc::clone(&calls);
    let follower = tokio::spawn(async move {
        follower_cache
            .get_or_load_once_stale_while_refreshing::<(), _, _>(
                key,
                Duration::from_millis(10),
                Duration::from_secs(1),
                || async move {
                    follower_calls.fetch_add(1, Ordering::AcqRel);
                    Ok(Some(2))
                },
                CacheLoadObserver::default(),
            )
            .await
    });

    assert_eq!(follower.await.unwrap().unwrap(), Some(1));
    assert_eq!(calls.load(Ordering::Acquire), 1);
    assert!(
        follower_started.elapsed() < Duration::from_millis(50),
        "follower should reuse cold-loaded stale value without reloading"
    );
}

#[tokio::test]
async fn value_cache_clear_releases_same_key_followers() {
    let cache = Arc::new(ValueCache::<String, u64>::default());
    let leader_cache = Arc::clone(&cache);
    let leader = tokio::spawn(async move {
        leader_cache
            .get_or_load::<(), _, _>("stuck-key".to_string(), Duration::from_secs(60), || async {
                std::future::pending::<()>().await;
                Ok(Some(1))
            })
            .await
    });
    tokio::time::sleep(Duration::from_millis(10)).await;

    let follower_cache = Arc::clone(&cache);
    let follower = tokio::spawn(async move {
        follower_cache
            .get_or_load::<(), _, _>("stuck-key".to_string(), Duration::from_secs(60), || async {
                Ok(Some(2))
            })
            .await
    });
    tokio::time::sleep(Duration::from_millis(10)).await;

    cache.clear();
    let value = tokio::time::timeout(Duration::from_millis(200), follower)
        .await
        .expect("clear should wake followers")
        .unwrap()
        .unwrap();
    assert_eq!(value, Some(2));

    leader.abort();
    let _ = leader.await;
}

#[tokio::test]
async fn value_cache_direct_insert_rejects_older_inflight_publication() {
    let cache = Arc::new(ValueCache::<String, u64>::default());
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let follower_loads = Arc::new(AtomicUsize::new(0));

    let leader_cache = Arc::clone(&cache);
    let leader_started = Arc::clone(&started);
    let leader_release = Arc::clone(&release);
    let leader = tokio::spawn(async move {
        leader_cache
            .get_or_load::<(), _, _>("insert-key".to_string(), Duration::from_secs(60), || {
                let started = Arc::clone(&leader_started);
                let release = Arc::clone(&leader_release);
                async move {
                    started.notify_one();
                    release.notified().await;
                    Ok(Some(1))
                }
            })
            .await
    });

    tokio::time::timeout(Duration::from_secs(1), started.notified())
        .await
        .expect("leader should start loading");

    let follower_cache = Arc::clone(&cache);
    let follower_loads_for_task = Arc::clone(&follower_loads);
    let follower = tokio::spawn(async move {
        follower_cache
            .get_or_load::<(), _, _>("insert-key".to_string(), Duration::from_secs(60), || {
                let follower_loads = Arc::clone(&follower_loads_for_task);
                async move {
                    follower_loads.fetch_add(1, Ordering::AcqRel);
                    Ok(Some(3))
                }
            })
            .await
    });
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let follower_registered = cache
                .singleflight
                .inflight
                .lock()
                .ok()
                .and_then(|inflight| inflight.values().next().cloned())
                .is_some_and(|state| Arc::strong_count(&state) >= 4);
            if follower_registered {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("follower should register behind the old leader");

    cache.insert("insert-key".to_string(), Some(2), Duration::from_secs(60));
    assert_eq!(
        follower
            .await
            .expect("follower should join")
            .expect("follower should reuse the direct write"),
        Some(2)
    );
    assert_eq!(follower_loads.load(Ordering::Acquire), 0);

    release.notify_one();
    assert_eq!(leader.await.expect("leader should join").unwrap(), Some(1));
    assert_eq!(
        cache.get(&"insert-key".to_string(), Duration::from_secs(60)),
        Some(Some(2))
    );
}

#[tokio::test]
async fn value_cache_clear_prevents_old_leader_from_reinserting_stale_value() {
    let cache = Arc::new(ValueCache::<String, u64>::default());
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());

    let leader_cache = Arc::clone(&cache);
    let leader_started = Arc::clone(&started);
    let leader_release = Arc::clone(&release);
    let leader = tokio::spawn(async move {
        leader_cache
            .get_or_load::<(), _, _>("epoch-key".to_string(), Duration::from_secs(60), || {
                let started = Arc::clone(&leader_started);
                let release = Arc::clone(&leader_release);
                async move {
                    started.notify_one();
                    release.notified().await;
                    Ok(Some(1))
                }
            })
            .await
    });

    tokio::time::timeout(Duration::from_secs(1), started.notified())
        .await
        .expect("leader should start loading");
    cache.clear();

    let fresh = cache
        .get_or_load::<(), _, _>("epoch-key".to_string(), Duration::from_secs(60), || async {
            Ok(Some(2))
        })
        .await
        .expect("fresh load should succeed");
    assert_eq!(fresh, Some(2));

    release.notify_one();
    assert_eq!(leader.await.expect("leader should join").unwrap(), Some(1));
    assert_eq!(
        cache.get(&"epoch-key".to_string(), Duration::from_secs(60)),
        Some(Some(2))
    );
}
