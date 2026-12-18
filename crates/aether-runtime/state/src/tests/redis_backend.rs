use super::*;

#[tokio::test]
async fn redis_runtime_reuses_fixed_connections_for_repeated_operations() {
    let Some(redis) = TestRedisServer::start().await else {
        return;
    };
    let runtime = RuntimeState::redis(
        RedisClientConfig {
            url: redis.redis_url.clone(),
            key_prefix: Some(format!("aether-runtime-test-{}", std::process::id())),
        },
        Some(1_000),
    )
    .await
    .expect("runtime should connect");
    let before = runtime
        .redis_diagnostics()
        .await
        .expect("diagnostics")
        .expect("redis diagnostics")
        .total_connections_received
        .expect("total connections");

    for index in 0..200 {
        let key = format!("kv:{index}");
        runtime
            .kv_set(
                &key,
                format!("value-{index}"),
                Some(Duration::from_secs(30)),
            )
            .await
            .expect("set");
        assert_eq!(
            runtime.kv_get(&key).await.expect("get").as_deref(),
            Some(format!("value-{index}").as_str())
        );
    }

    let after = runtime
        .redis_diagnostics()
        .await
        .expect("diagnostics")
        .expect("redis diagnostics")
        .total_connections_received
        .expect("total connections");
    assert_eq!(
        after, before,
        "runtime Redis operations should reuse initialized lanes"
    );
}

#[tokio::test]
async fn redis_runtime_instances_share_ttl_kv_across_reinitialization() {
    let external_redis_url = std::env::var("AETHER_TEST_REDIS_URL")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let redis = if external_redis_url.is_none() {
        TestRedisServer::start().await
    } else {
        None
    };
    let Some(redis_url) =
        external_redis_url.or_else(|| redis.as_ref().map(|redis| redis.redis_url.clone()))
    else {
        return;
    };
    let key_prefix = format!("aether-history-test-{}", std::process::id());
    let runtime_config = || RedisClientConfig {
        url: redis_url.clone(),
        key_prefix: Some(key_prefix.clone()),
    };
    let writer = RuntimeState::redis(runtime_config(), Some(1_000))
        .await
        .expect("writer runtime should connect");
    let reader = RuntimeState::redis(runtime_config(), Some(1_000))
        .await
        .expect("reader runtime should connect");
    let history_key = "ai:responses:history:v1:shared-record";

    writer
        .kv_set(
            history_key,
            "persisted-history",
            Some(Duration::from_secs(30)),
        )
        .await
        .expect("writer should persist history");
    assert_eq!(
        reader
            .kv_get(history_key)
            .await
            .expect("reader get")
            .as_deref(),
        Some("persisted-history")
    );

    drop(writer);
    drop(reader);
    let restarted = RuntimeState::redis(runtime_config(), Some(1_000))
        .await
        .expect("restarted runtime should connect");
    assert_eq!(
        restarted
            .kv_get(history_key)
            .await
            .expect("restarted get")
            .as_deref(),
        Some("persisted-history")
    );
    assert!(matches!(
        restarted
            .kv_ttl_seconds(history_key)
            .await
            .expect("history ttl"),
        Some(1..=30)
    ));
}

#[tokio::test]
async fn redis_lock_fencing_tokens_increase_and_expired_lease_cannot_renew() {
    let Some((_redis, runtime)) = redis_runtime_for_test("lock-fencing").await else {
        return;
    };
    let first = runtime
        .lock_try_acquire("fencing", "node-a", Duration::from_millis(20))
        .await
        .expect("first acquire")
        .expect("first lease");
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(!runtime
        .lock_renew(&first, Duration::from_secs(1))
        .await
        .expect("expired renew should be rejected"));

    let second = runtime
        .lock_try_acquire("fencing", "node-b", Duration::from_secs(1))
        .await
        .expect("second acquire")
        .expect("second lease");
    assert!(second.fencing_token > first.fencing_token);
    assert!(runtime.lock_release(&second).await.expect("second release"));

    let third = runtime
        .lock_try_acquire("fencing", "node-c", Duration::from_secs(1))
        .await
        .expect("third acquire")
        .expect("third lease");
    assert!(third.fencing_token > second.fencing_token);
}

#[tokio::test]
async fn redis_blocking_stream_read_does_not_block_fast_lane() {
    let Some(redis) = TestRedisServer::start().await else {
        return;
    };
    let runtime = RuntimeState::redis(
        RedisClientConfig {
            url: redis.redis_url.clone(),
            key_prefix: Some(format!("aether-block-test-{}", std::process::id())),
        },
        Some(1_000),
    )
    .await
    .expect("runtime should connect");
    RuntimeQueueStore::ensure_consumer_group(&runtime, "blocking-stream", "workers", "0-0")
        .await
        .expect("consumer group");

    let blocking_runtime = runtime.clone();
    let blocking = tokio::spawn(async move {
        RuntimeQueueStore::read_group(
            &blocking_runtime,
            "blocking-stream",
            "workers",
            "consumer-a",
            1,
            Some(500),
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(50)).await;

    runtime
        .kv_set("fast-lane", "ok", Some(Duration::from_secs(30)))
        .await
        .expect("fast lane set should complete while stream read blocks");
    assert_eq!(
        runtime
            .kv_get("fast-lane")
            .await
            .expect("fast lane get")
            .as_deref(),
        Some("ok")
    );
    let _ = blocking.await.expect("blocking task join");
}

#[tokio::test]
async fn redis_concurrent_blocking_stream_reads_do_not_share_single_connection() {
    let Some(redis) = TestRedisServer::start().await else {
        return;
    };
    let runtime = RuntimeState::redis(
        RedisClientConfig {
            url: redis.redis_url.clone(),
            key_prefix: Some(format!("aether-block-pool-test-{}", std::process::id())),
        },
        Some(1_000),
    )
    .await
    .expect("runtime should connect");
    RuntimeQueueStore::ensure_consumer_group(&runtime, "blocking-stream", "workers", "0-0")
        .await
        .expect("consumer group");

    let mut handles = Vec::new();
    for index in 0..4 {
        let blocking_runtime = runtime.clone();
        handles.push(tokio::spawn(async move {
            let consumer = format!("consumer-{index}");
            RuntimeQueueStore::read_group(
                &blocking_runtime,
                "blocking-stream",
                "workers",
                &consumer,
                1,
                Some(600),
            )
            .await
        }));
    }

    for handle in handles {
        let result = handle.await.expect("blocking task join");
        assert!(
            !matches!(result, Err(DataLayerError::TimedOut(_))),
            "concurrent blocking stream reads should not queue behind one connection"
        );
        assert!(result.expect("blocking read should succeed").is_empty());
    }
}

#[tokio::test]
async fn redis_large_stream_batches_preserve_fields_across_read_reclaim_and_ack() {
    let Some(redis) = TestRedisServer::start().await else {
        return;
    };
    for protocol in ["resp2", "resp3"] {
        let runtime = RuntimeState::redis(
            RedisClientConfig {
                url: format!("{}?protocol={protocol}", redis.redis_url),
                key_prefix: Some(format!("large-batch-{protocol}")),
            },
            Some(5_000),
        )
        .await
        .expect("large batch runtime should connect");
        let stream = "usage:large-batch";
        let group = "workers";
        RuntimeQueueStore::ensure_consumer_group(&runtime, stream, group, "0-0")
            .await
            .unwrap();
        let payload = format!(
            "{}\r\n\"escaped\"\\\u{4e2d}\u{6587}",
            "x".repeat(512 * 1024)
        );
        let mut expected = BTreeMap::new();
        for sequence in 0..24 {
            let fields = BTreeMap::from([
                ("payload".to_string(), payload.clone()),
                ("sequence".to_string(), sequence.to_string()),
                ("legacy_marker".to_string(), "preserve exactly".to_string()),
            ]);
            let id = RuntimeQueueStore::append_fields_with_maxlen(&runtime, stream, &fields, None)
                .await
                .unwrap();
            expected.insert(id, sequence.to_string());
        }
        let mut readers = tokio::task::JoinSet::new();
        for index in 0..3 {
            let runtime = runtime.clone();
            readers.spawn(async move {
                RuntimeQueueStore::read_group(
                    &runtime,
                    stream,
                    group,
                    &format!("reader-{index}"),
                    8,
                    Some(1),
                )
                .await
                .unwrap()
            });
        }
        let mut delivered = std::collections::BTreeSet::new();
        while let Some(entries) = readers.join_next().await {
            let entries = entries.unwrap();
            assert_eq!(entries.len(), 8);
            for entry in entries {
                assert_eq!(entry.fields.len(), 3);
                assert_eq!(entry.fields["payload"].as_bytes(), payload.as_bytes());
                assert_eq!(entry.fields["sequence"], expected[&entry.id]);
                assert_eq!(entry.fields["legacy_marker"], "preserve exactly");
                assert!(delivered.insert(entry.id));
            }
        }
        assert_eq!(delivered.len(), 24);
        let stats = RuntimeQueueStore::stats(&runtime, stream, Some(group))
            .await
            .unwrap();
        assert_eq!(stats.group_pending, 24);
        assert_eq!(stats.group_lag, Some(0));

        tokio::time::sleep(Duration::from_millis(20)).await;
        let mut reclaimed = std::collections::BTreeSet::new();
        while reclaimed.len() < 24 {
            let entries = RuntimeQueueStore::claim_stale(
                &runtime,
                stream,
                group,
                "retry-consumer",
                "0-0",
                RuntimeQueueReclaimConfig {
                    min_idle_ms: 1,
                    count: 5,
                },
            )
            .await
            .unwrap();
            assert!(!entries.is_empty());
            assert!(entries.len() <= 5);
            let mut ids = Vec::new();
            for entry in entries {
                assert_eq!(entry.fields.len(), 3);
                assert_eq!(entry.fields["payload"].as_bytes(), payload.as_bytes());
                assert_eq!(entry.fields["sequence"], expected[&entry.id]);
                assert_eq!(entry.fields["legacy_marker"], "preserve exactly");
                assert!(reclaimed.insert(entry.id.clone()));
                ids.push(entry.id);
            }
            assert_eq!(
                RuntimeQueueStore::ack(&runtime, stream, group, &ids)
                    .await
                    .unwrap(),
                ids.len()
            );
            assert_eq!(
                RuntimeQueueStore::delete(&runtime, stream, &ids)
                    .await
                    .unwrap(),
                ids.len()
            );
        }
        assert_eq!(reclaimed, delivered);
        let stats = RuntimeQueueStore::stats(&runtime, stream, Some(group))
            .await
            .unwrap();
        assert_eq!(stats.stream_length, 0);
        assert_eq!(stats.group_pending, 0);
        assert_eq!(stats.group_lag, Some(0));
        eprintln!("verified {protocol}: 24 large records, 3 readers, read/reclaim/ack complete");
    }
}

#[tokio::test]
async fn redis_connection_manager_recovers_after_restart() {
    let Some(mut redis) = TestRedisServer::start().await else {
        return;
    };
    let runtime = RuntimeState::redis(
        RedisClientConfig {
            url: redis.redis_url.clone(),
            key_prefix: Some(format!("aether-restart-test-{}", std::process::id())),
        },
        Some(500),
    )
    .await
    .expect("runtime should connect");
    runtime
        .kv_set("before-restart", "ok", Some(Duration::from_secs(30)))
        .await
        .expect("initial set");

    redis.stop();
    let _ = runtime
        .kv_set("during-restart", "may-fail", Some(Duration::from_secs(30)))
        .await;
    redis.restart().await.expect("redis restart");

    let mut recovered = false;
    for _ in 0..20 {
        if runtime
            .kv_set("after-restart", "ok", Some(Duration::from_secs(30)))
            .await
            .is_ok()
        {
            recovered = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        recovered,
        "connection manager should reconnect after restart"
    );
}

#[test]
fn redis_stream_timeout_expands_past_blocking_read() {
    assert_eq!(
        redis_stream_command_timeout_for_block(Some(1_000), Some(1_000)),
        Some(2_000)
    );
    assert_eq!(
        redis_stream_command_timeout_for_block(Some(5_000), Some(500)),
        Some(5_000)
    );
    assert_eq!(
        redis_stream_command_timeout_for_block(None, Some(500)),
        None
    );
}
