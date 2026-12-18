use super::*;

#[tokio::test]
async fn memory_kv_expires_entries() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    runtime
        .kv_set("hello", "world", Some(Duration::from_millis(5)))
        .await
        .expect("set should succeed");
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert_eq!(runtime.kv_get("hello").await.expect("get"), None);
    assert!(!runtime.kv_exists("hello").await.expect("exists"));
}

#[tokio::test]
async fn memory_kv_take_consumes_entry_once() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    runtime
        .kv_set("nonce", "payload", Some(Duration::from_secs(60)))
        .await
        .expect("set should succeed");
    assert_eq!(
        runtime.kv_take("nonce").await.expect("take").as_deref(),
        Some("payload")
    );
    assert_eq!(runtime.kv_take("nonce").await.expect("take"), None);
}

#[tokio::test]
async fn memory_rate_limit_rejects_after_limit() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let input = RateLimitInput {
        user_key: "rpm:user:1:1",
        key_key: "rpm:key:1:1",
        bucket: 1,
        user_limit: 1,
        key_limit: 0,
        ttl_seconds: 60,
    };
    assert!(matches!(
        runtime
            .check_and_consume_rate_limit(input)
            .await
            .expect("first"),
        RateLimitCheck::Allowed { .. }
    ));
    assert_eq!(
        runtime
            .rate_limit_count(input.user_key, input.bucket)
            .await
            .expect("count after first"),
        1
    );
    assert_eq!(
        runtime
            .check_and_consume_rate_limit(input)
            .await
            .expect("second"),
        RateLimitCheck::Rejected {
            scope: RateLimitScope::User,
            limit: 1
        }
    );
    assert_eq!(
        runtime
            .rate_limit_count(input.user_key, input.bucket)
            .await
            .expect("count after reject"),
        1
    );
}

#[tokio::test]
async fn memory_rate_limit_keeps_user_limit_atomic_across_api_keys() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let first_key = RateLimitInput {
        user_key: "rpm:user:shared:1",
        key_key: "rpm:key:first:1",
        bucket: 1,
        user_limit: 2,
        key_limit: 10,
        ttl_seconds: 60,
    };
    let second_key = RateLimitInput {
        key_key: "rpm:key:second:1",
        ..first_key
    };

    assert!(matches!(
        runtime
            .check_and_consume_rate_limit(first_key)
            .await
            .expect("first key"),
        RateLimitCheck::Allowed { .. }
    ));
    assert!(matches!(
        runtime
            .check_and_consume_rate_limit(second_key)
            .await
            .expect("second key"),
        RateLimitCheck::Allowed { .. }
    ));
    assert_eq!(
        runtime
            .check_and_consume_rate_limit(first_key)
            .await
            .expect("user limit"),
        RateLimitCheck::Rejected {
            scope: RateLimitScope::User,
            limit: 2,
        }
    );
    assert_eq!(
        runtime
            .rate_limit_count(first_key.user_key, first_key.bucket)
            .await
            .expect("user count"),
        2
    );
    assert_eq!(
        runtime
            .rate_limit_count(first_key.key_key, first_key.bucket)
            .await
            .expect("first key count"),
        1
    );
    assert_eq!(
        runtime
            .rate_limit_count(second_key.key_key, second_key.bucket)
            .await
            .expect("second key count"),
        1
    );
}

#[tokio::test]
async fn memory_usage_limits_check_all_windows_before_consuming() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let rules = [
        UsageLimitRule {
            key: "usage:{user-1}:qps",
            limit: 2,
            window_seconds: 10,
            retention_seconds: 10,
        },
        UsageLimitRule {
            key: "usage:{user-1}:weekly",
            limit: 1,
            window_seconds: 60,
            retention_seconds: 60,
        },
    ];

    assert_eq!(
        runtime
            .check_and_consume_usage_limits(UsageLimitInput {
                rules: &rules,
                event_id: "request-1",
                now_unix_ms: 100_000,
            })
            .await
            .expect("first request"),
        UsageLimitCheck::Allowed
    );
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(UsageLimitInput {
                rules: &rules,
                event_id: "request-2",
                now_unix_ms: 105_000,
            })
            .await
            .expect("second request"),
        UsageLimitCheck::Rejected {
            rule_index: 1,
            limit: 1,
            retry_after: 55,
        }
    );

    let qps_only = [rules[0]];
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(UsageLimitInput {
                rules: &qps_only,
                event_id: "request-3",
                now_unix_ms: 105_000,
            })
            .await
            .expect("weekly rejection must not consume qps"),
        UsageLimitCheck::Allowed
    );
}

#[tokio::test]
async fn memory_usage_limits_are_true_sliding_windows_and_idempotent() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let rules = [UsageLimitRule {
        key: "usage:{user-1}:rolling-10",
        limit: 2,
        window_seconds: 10,
        retention_seconds: 10,
    }];
    let consume = |event_id, now_unix_ms| UsageLimitInput {
        rules: &rules,
        event_id,
        now_unix_ms,
    };

    assert_eq!(
        runtime
            .check_and_consume_usage_limits(consume("request-1", 100_000))
            .await
            .unwrap(),
        UsageLimitCheck::Allowed
    );
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(consume("request-2", 105_000))
            .await
            .unwrap(),
        UsageLimitCheck::Allowed
    );
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(consume("request-2", 106_000))
            .await
            .unwrap(),
        UsageLimitCheck::Allowed,
        "replaying the same event must not consume twice"
    );
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(consume("request-3", 109_000))
            .await
            .unwrap(),
        UsageLimitCheck::Rejected {
            rule_index: 0,
            limit: 2,
            retry_after: 1,
        }
    );
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(consume("request-3", 110_000))
            .await
            .unwrap(),
        UsageLimitCheck::Allowed,
        "the event at the exact rolling cutoff must expire"
    );
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(consume("request-4", 111_000))
            .await
            .unwrap(),
        UsageLimitCheck::Rejected {
            rule_index: 0,
            limit: 2,
            retry_after: 4,
        },
        "the first event's expiry must not reset when later events arrive"
    );
}

#[tokio::test]
async fn usage_limit_input_requires_unique_co_located_rule_keys() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let different_tags = [
        UsageLimitRule {
            key: "usage:{user-1}:one",
            limit: 1,
            window_seconds: 1,
            retention_seconds: 1,
        },
        UsageLimitRule {
            key: "usage:{user-2}:two",
            limit: 1,
            window_seconds: 1,
            retention_seconds: 1,
        },
    ];
    assert!(matches!(
        runtime
            .check_and_consume_usage_limits(UsageLimitInput {
                rules: &different_tags,
                event_id: "request-1",
                now_unix_ms: 100_000,
            })
            .await,
        Err(DataLayerError::InvalidInput(_))
    ));

    let zero_retention = [UsageLimitRule {
        retention_seconds: 0,
        ..different_tags[0]
    }];
    assert!(matches!(
        runtime
            .check_and_consume_usage_limits(UsageLimitInput {
                rules: &zero_retention,
                event_id: "request-1",
                now_unix_ms: 100_000,
            })
            .await,
        Err(DataLayerError::InvalidInput(message))
            if message.contains("retention_seconds")
    ));

    let duplicate_keys = [different_tags[0], different_tags[0]];
    assert!(matches!(
        runtime
            .check_and_consume_usage_limits(UsageLimitInput {
                rules: &duplicate_keys,
                event_id: "request-1",
                now_unix_ms: 100_000,
            })
            .await,
        Err(DataLayerError::InvalidInput(_))
    ));
}

#[tokio::test]
async fn memory_usage_limits_apply_the_current_window_when_configuration_changes() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let long_window = [UsageLimitRule {
        key: "usage:{user-1}:changing-window",
        limit: 1,
        window_seconds: 60,
        retention_seconds: 60,
    }];
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(UsageLimitInput {
                rules: &long_window,
                event_id: "request-1",
                now_unix_ms: 100_000,
            })
            .await
            .unwrap(),
        UsageLimitCheck::Allowed
    );

    let short_window = [UsageLimitRule {
        window_seconds: 10,
        retention_seconds: 10,
        ..long_window[0]
    }];
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(UsageLimitInput {
                rules: &short_window,
                event_id: "request-2",
                now_unix_ms: 111_000,
            })
            .await
            .unwrap(),
        UsageLimitCheck::Allowed,
        "the old event is outside the newly configured shorter window"
    );
}

#[tokio::test]
async fn memory_usage_limits_keep_subsecond_events_in_a_one_second_window() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let rules = [UsageLimitRule {
        key: "usage:{user-1}:qps",
        limit: 1,
        window_seconds: 1,
        retention_seconds: 1,
    }];
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(UsageLimitInput {
                rules: &rules,
                event_id: "request-1",
                now_unix_ms: 1_900,
            })
            .await
            .unwrap(),
        UsageLimitCheck::Allowed
    );
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(UsageLimitInput {
                rules: &rules,
                event_id: "request-2",
                now_unix_ms: 2_100,
            })
            .await
            .unwrap(),
        UsageLimitCheck::Rejected {
            rule_index: 0,
            limit: 1,
            retry_after: 1,
        }
    );
}

#[tokio::test]
async fn memory_usage_limits_do_not_expire_epoch_events_before_the_window_elapses() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let rules = [UsageLimitRule {
        key: "usage:{user-1}:epoch",
        limit: 1,
        window_seconds: 1,
        retention_seconds: 1,
    }];
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(UsageLimitInput {
                rules: &rules,
                event_id: "request-1",
                now_unix_ms: 0,
            })
            .await
            .unwrap(),
        UsageLimitCheck::Allowed
    );
    assert_eq!(
        runtime
            .check_and_consume_usage_limits(UsageLimitInput {
                rules: &rules,
                event_id: "request-2",
                now_unix_ms: 500,
            })
            .await
            .unwrap(),
        UsageLimitCheck::Rejected {
            rule_index: 0,
            limit: 1,
            retry_after: 1,
        }
    );
}

#[test]
fn runtime_memory_usage_limit_capacity_must_be_positive() {
    let mut config = RuntimeStateConfig::memory();
    config.memory.max_usage_limit_windows = 0;
    assert!(matches!(
        config.validate(),
        Err(DataLayerError::InvalidConfiguration(message))
            if message.contains("max_usage_limit_windows")
    ));

    let mut config = RuntimeStateConfig::memory();
    config.memory.max_usage_limit_events = 0;
    assert!(matches!(
        config.validate(),
        Err(DataLayerError::InvalidConfiguration(message))
            if message.contains("max_usage_limit_events")
    ));
}

#[tokio::test]
async fn memory_rate_limit_concurrent_checks_do_not_exceed_limit() {
    let runtime = std::sync::Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let input = RateLimitInput {
        user_key: "rpm:user:concurrent:1",
        key_key: "rpm:key:concurrent:1",
        bucket: 1,
        user_limit: 32,
        key_limit: 64,
        ttl_seconds: 60,
    };
    let mut tasks = Vec::new();
    for _ in 0..128 {
        let runtime = std::sync::Arc::clone(&runtime);
        tasks.push(tokio::spawn(async move {
            runtime
                .check_and_consume_rate_limit(input)
                .await
                .expect("concurrent rate-limit check")
        }));
    }

    let mut allowed = 0;
    let mut rejected = 0;
    for task in tasks {
        match task.await.expect("rate-limit task") {
            RateLimitCheck::Allowed { .. } => allowed += 1,
            RateLimitCheck::Rejected {
                scope: RateLimitScope::User,
                limit: 32,
            } => rejected += 1,
            other => panic!("unexpected rate-limit result: {other:?}"),
        }
    }
    assert_eq!(allowed, 32);
    assert_eq!(rejected, 96);
}

#[tokio::test]
async fn memory_lock_fencing_tokens_increase_after_release() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let first = runtime
        .lock_try_acquire("fencing", "node-a", Duration::from_secs(1))
        .await
        .expect("first acquire")
        .expect("first lease");
    assert!(first.fencing_token > 0);
    assert!(runtime.lock_release(&first).await.expect("first release"));

    let second = runtime
        .lock_try_acquire("fencing", "node-b", Duration::from_secs(1))
        .await
        .expect("second acquire")
        .expect("second lease");
    assert!(second.fencing_token > first.fencing_token);
}

#[tokio::test]
async fn memory_expired_lock_cannot_be_renewed() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let expired = runtime
        .lock_try_acquire("expired-fencing", "node-a", Duration::from_millis(10))
        .await
        .expect("acquire")
        .expect("lease");
    tokio::time::sleep(Duration::from_millis(30)).await;

    assert!(!runtime
        .lock_renew(&expired, Duration::from_secs(1))
        .await
        .expect("expired renew should be rejected"));
    let replacement = runtime
        .lock_try_acquire("expired-fencing", "node-b", Duration::from_secs(1))
        .await
        .expect("replacement acquire")
        .expect("replacement lease");
    assert!(replacement.fencing_token > expired.fencing_token);
}

#[tokio::test]
async fn memory_semaphore_holds_until_permit_drop() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let gate = runtime
        .semaphore("test", 1, RuntimeSemaphoreConfig::default())
        .expect("gate should build");
    let permit = gate.try_acquire().await.expect("first permit");
    assert!(matches!(
        gate.try_acquire().await.expect_err("second rejected"),
        RuntimeSemaphoreError::Saturated { .. }
    ));
    drop(permit);
    tokio::time::sleep(Duration::from_millis(5)).await;
    assert_eq!(gate.snapshot().await.expect("snapshot").in_flight, 0);
}

#[tokio::test]
async fn keyed_memory_semaphores_share_only_the_same_subject_key() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let first = runtime
        .keyed_semaphore(
            "plan_usage_concurrency",
            "admission:plan_usage_concurrency:user-1",
            1,
            RuntimeSemaphoreConfig::default(),
        )
        .expect("first gate");
    let same_subject = runtime
        .keyed_semaphore(
            "plan_usage_concurrency",
            "admission:plan_usage_concurrency:user-1",
            1,
            RuntimeSemaphoreConfig::default(),
        )
        .expect("same subject gate");
    let other_subject = runtime
        .keyed_semaphore(
            "plan_usage_concurrency",
            "admission:plan_usage_concurrency:user-2",
            1,
            RuntimeSemaphoreConfig::default(),
        )
        .expect("other subject gate");

    let permit = first.try_acquire().await.expect("first permit");
    assert!(matches!(
        same_subject.try_acquire().await,
        Err(RuntimeSemaphoreError::Saturated { limit: 1, .. })
    ));
    assert!(other_subject.try_acquire().await.is_ok());
    drop(permit);
    for _ in 0..20 {
        if same_subject.snapshot().await.expect("snapshot").in_flight == 0 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert!(same_subject.try_acquire().await.is_ok());
}

#[tokio::test]
async fn memory_keyed_semaphores_isolate_resource_capacity() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let first = runtime
        .keyed_semaphore(
            "provider_key",
            "key-a",
            1,
            RuntimeSemaphoreConfig::default(),
        )
        .expect("first gate should build");
    let second = runtime
        .keyed_semaphore(
            "provider_key",
            "key-b",
            1,
            RuntimeSemaphoreConfig::default(),
        )
        .expect("second gate should build");
    let permit = first.try_acquire().await.expect("first permit");

    assert!(matches!(
        first
            .try_acquire()
            .await
            .expect_err("same key should saturate"),
        RuntimeSemaphoreError::Saturated { .. }
    ));
    let second_permit = second
        .try_acquire()
        .await
        .expect("different key should retain independent capacity");

    drop(second_permit);
    drop(permit);
}

#[tokio::test(flavor = "current_thread")]
async fn memory_semaphore_marks_permit_unhealthy_after_lease_loss() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let gate = runtime
        .semaphore(
            "lease-health",
            1,
            RuntimeSemaphoreConfig {
                lease_ttl_ms: 20,
                renew_interval_ms: 5,
                command_timeout_ms: Some(50),
            },
        )
        .expect("gate should build");
    let permit = gate.try_acquire().await.expect("permit should acquire");
    assert!(aether_runtime_base::AdmissionPermitHealth::is_healthy(
        &permit
    ));

    std::thread::sleep(Duration::from_millis(30));
    tokio::time::sleep(Duration::from_millis(10)).await;

    assert!(!aether_runtime_base::AdmissionPermitHealth::is_healthy(
        &permit
    ));
}

#[tokio::test]
async fn memory_blocking_queue_read_does_not_block_kv_operations() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    RuntimeQueueStore::ensure_consumer_group(&runtime, "memory-blocking", "workers", "0-0")
        .await
        .expect("consumer group");

    let blocking_runtime = runtime.clone();
    let blocking = tokio::spawn(async move {
        RuntimeQueueStore::read_group(
            &blocking_runtime,
            "memory-blocking",
            "workers",
            "consumer-a",
            1,
            Some(100),
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(10)).await;

    runtime
        .kv_set("memory-fast-lane", "ok", Some(Duration::from_millis(100)))
        .await
        .expect("set should complete while memory stream read blocks");
    assert_eq!(
        runtime
            .kv_get("memory-fast-lane")
            .await
            .expect("get")
            .as_deref(),
        Some("ok")
    );
    assert!(blocking
        .await
        .expect("blocking task join")
        .expect("read should complete")
        .is_empty());
}
