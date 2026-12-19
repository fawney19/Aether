use super::*;

#[tokio::test]
async fn runtime_backends_share_atomic_kv_set_if_absent_contract() {
    let memory = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    assert_kv_set_if_absent_contract(&memory).await;

    let Some((_redis, redis_runtime)) = redis_runtime_for_test("kv-set-if-absent").await else {
        return;
    };
    assert_kv_set_if_absent_contract(&redis_runtime).await;
}

#[tokio::test]
async fn runtime_backends_share_kv_score_and_queue_contracts() {
    let memory = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    assert_kv_score_and_queue_contract(&memory).await;

    let Some((_redis, redis_runtime)) = redis_runtime_for_test("shared-contract").await else {
        return;
    };
    assert_kv_score_and_queue_contract(&redis_runtime).await;
}

#[tokio::test]
async fn runtime_backends_scan_multiple_literal_prefixes_without_duplicate_keys() {
    async fn exercise(runtime: &RuntimeState) {
        for key in ["model:id:b", "model:id:a", "user:1", "user:2", "other:3"] {
            runtime.kv_set(key, "value", None).await.unwrap();
        }
        let keys = runtime
            .scan_key_prefixes(&["model:", "model:id:", "user:1", "other:*"], 1)
            .await
            .unwrap();
        assert_eq!(keys, ["model:id:a", "model:id:b", "user:1"]);
        assert!(runtime
            .scan_key_prefixes(&[""], 1)
            .await
            .unwrap()
            .is_empty());
        assert!(runtime.scan_key_prefixes(&[], 1).await.unwrap().is_empty());
    }
    exercise(&RuntimeState::memory(MemoryRuntimeStateConfig::default())).await;
    if let Some((_redis, runtime)) = redis_runtime_for_test("prefix-scan").await {
        exercise(&runtime).await;
    }
}

#[tokio::test]
async fn runtime_backends_reject_invalid_shared_inputs() {
    let memory = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    assert_invalid_shared_inputs(&memory).await;

    let Some((_redis, redis_runtime)) = redis_runtime_for_test("invalid-contract").await else {
        return;
    };
    assert_invalid_shared_inputs(&redis_runtime).await;
}

async fn assert_kv_score_and_queue_contract(runtime: &RuntimeState) {
    runtime
        .kv_set("contract:ttl:set", "value", Some(Duration::from_millis(30)))
        .await
        .expect("set with ttl");
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        runtime.kv_get("contract:ttl:set").await.expect("ttl get"),
        None
    );

    runtime
        .kv_set("contract:ttl:expire", "value", None)
        .await
        .expect("set without ttl");
    assert!(runtime
        .key_expire("contract:ttl:expire", Duration::from_millis(30))
        .await
        .expect("expire existing key"));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        runtime
            .kv_get("contract:ttl:expire")
            .await
            .expect("expired get"),
        None
    );

    runtime
        .kv_set("contract:ttl:zero", "value", None)
        .await
        .expect("set zero ttl key");
    assert!(runtime
        .key_expire("contract:ttl:zero", Duration::ZERO)
        .await
        .expect("zero expire existing key"));
    assert_eq!(
        runtime
            .kv_get("contract:ttl:zero")
            .await
            .expect("zero expired get"),
        None
    );

    runtime
        .set_add("contract:set", "member")
        .await
        .expect("set add");
    let requested = ["no", "member", "member"].map(String::from);
    runtime.set_add("contract:set", "off-page").await.unwrap();
    assert_eq!(
        runtime
            .set_membership("contract:set", &requested)
            .await
            .unwrap(),
        (2, vec![false, true, true])
    );
    assert_eq!(
        runtime.set_membership("contract:set", &[]).await.unwrap(),
        (2, vec![])
    );
    assert!(runtime
        .key_expire("contract:set", Duration::from_millis(30))
        .await
        .expect("expire set"));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(runtime.set_len("contract:set").await.expect("set len"), 0);
    assert_eq!(
        runtime
            .set_membership("contract:set", &requested)
            .await
            .unwrap(),
        (0, vec![false; 3])
    );

    for (member, score) in [("a", 1.0), ("b", 2.0), ("c", 3.0), ("d", 4.0)] {
        runtime
            .score_set("contract:zset", member, score)
            .await
            .expect("score set");
    }
    assert_eq!(
        runtime
            .score_range_by_min("contract:zset", 0.0)
            .await
            .expect("score range"),
        vec!["a", "b", "c", "d"]
    );
    assert_eq!(
        runtime
            .score_remove_by_rank("contract:zset", 0, -3)
            .await
            .expect("rank trim"),
        2
    );
    assert_eq!(
        runtime
            .score_many(
                "contract:zset",
                &["a".to_string(), "b".to_string(), "c".to_string()]
            )
            .await
            .expect("score many"),
        vec![None, None, Some(3.0)]
    );
    assert!(runtime
        .key_expire("contract:zset", Duration::from_millis(30))
        .await
        .expect("expire zset"));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        runtime
            .score_len("contract:zset")
            .await
            .expect("expired zset len"),
        0
    );

    RuntimeQueueStore::ensure_consumer_group(runtime, "contract:stream", "workers", "0-0")
        .await
        .expect("consumer group");
    let fields = BTreeMap::from([("payload".to_string(), "one".to_string())]);
    let first = RuntimeQueueStore::append_fields_with_maxlen(
        runtime,
        "contract:stream",
        &fields,
        Some(100),
    )
    .await
    .expect("append first");
    let fields = BTreeMap::from([("payload".to_string(), "two".to_string())]);
    let second = RuntimeQueueStore::append_fields_with_maxlen(
        runtime,
        "contract:stream",
        &fields,
        Some(100),
    )
    .await
    .expect("append second");
    let delivered = RuntimeQueueStore::read_group(
        runtime,
        "contract:stream",
        "workers",
        "consumer-a",
        10,
        None,
    )
    .await
    .expect("read group");
    assert_eq!(
        delivered
            .iter()
            .map(|entry| entry.id.clone())
            .collect::<Vec<_>>(),
        vec![first.clone(), second.clone()]
    );
    let stats = RuntimeQueueStore::stats(runtime, "contract:stream", Some("workers"))
        .await
        .expect("queue stats");
    assert_eq!(stats.stream_length, 2);
    assert_eq!(stats.group_pending, 2);
    assert_eq!(stats.group_lag, Some(0));
    assert!(RuntimeQueueStore::read_group(
        runtime,
        "contract:stream",
        "workers",
        "consumer-a",
        10,
        None
    )
    .await
    .expect("second read")
    .is_empty());
    tokio::time::sleep(Duration::from_millis(20)).await;
    let claimed = RuntimeQueueStore::claim_stale(
        runtime,
        "contract:stream",
        "workers",
        "consumer-b",
        "0-0",
        RuntimeQueueReclaimConfig {
            min_idle_ms: 1,
            count: 10,
        },
    )
    .await
    .expect("claim stale");
    let ids = claimed
        .iter()
        .map(|entry| entry.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(ids, vec![first.clone(), second.clone()]);
    let stats = RuntimeQueueStore::stats(runtime, "contract:stream", Some("workers"))
        .await
        .expect("queue stats after claim");
    assert_eq!(stats.group_pending, 2);
    assert!(stats.oldest_pending_idle_ms.unwrap_or_default() <= 5000);
    assert_eq!(
        RuntimeQueueStore::ack(runtime, "contract:stream", "workers", &ids)
            .await
            .expect("ack"),
        2
    );
    assert_eq!(
        RuntimeQueueStore::delete(runtime, "contract:stream", &ids)
            .await
            .expect("delete"),
        2
    );
    let stats = RuntimeQueueStore::stats(runtime, "contract:stream", Some("workers"))
        .await
        .expect("queue stats after delete");
    assert_eq!(stats.stream_length, 0);
    assert_eq!(stats.group_pending, 0);
    assert_eq!(stats.group_lag, Some(0));
    assert!(RuntimeQueueStore::read_group(
        runtime,
        "contract:stream",
        "workers",
        "consumer-b",
        10,
        None
    )
    .await
    .expect("read after delete")
    .is_empty());
}

async fn assert_invalid_shared_inputs(runtime: &RuntimeState) {
    assert!(matches!(
        runtime
            .kv_set_if_absent("contract:invalid-ttl", "value", Duration::ZERO)
            .await,
        Err(DataLayerError::InvalidInput(_))
    ));
    assert!(matches!(
        runtime
            .score_set("contract:invalid-score", "nan", f64::NAN)
            .await,
        Err(DataLayerError::InvalidInput(_))
    ));
    assert!(matches!(
        RuntimeQueueStore::read_group(runtime, "", "workers", "consumer-a", 1, None).await,
        Err(DataLayerError::InvalidInput(_))
    ));
    assert!(matches!(
        RuntimeQueueStore::claim_stale(
            runtime,
            "contract:stream",
            "workers",
            "consumer-a",
            "0-0",
            RuntimeQueueReclaimConfig {
                min_idle_ms: 0,
                count: 1,
            },
        )
        .await,
        Err(DataLayerError::InvalidInput(_))
    ));
}

async fn assert_kv_set_if_absent_contract(runtime: &RuntimeState) {
    let key = "contract:kv:set-if-absent";
    assert!(runtime
        .kv_set_if_absent(key, "first", Duration::from_millis(30))
        .await
        .expect("first set-if-absent should succeed"));
    assert!(!runtime
        .kv_set_if_absent(key, "second", Duration::from_secs(30))
        .await
        .expect("duplicate set-if-absent should be rejected"));
    assert_eq!(
        runtime
            .kv_get(key)
            .await
            .expect("existing value should be readable")
            .as_deref(),
        Some("first"),
        "a rejected set-if-absent must not replace the existing value"
    );

    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(runtime
        .kv_set_if_absent(key, "after-expiry", Duration::from_secs(30))
        .await
        .expect("expired key should be reusable"));
    assert_eq!(
        runtime
            .kv_get(key)
            .await
            .expect("replacement value should be readable")
            .as_deref(),
        Some("after-expiry")
    );

    let concurrent_key = "contract:kv:set-if-absent:concurrent";
    let mut tasks = Vec::new();
    for index in 0..64 {
        let runtime = runtime.clone();
        tasks.push(tokio::spawn(async move {
            runtime
                .kv_set_if_absent(
                    concurrent_key,
                    format!("candidate-{index}"),
                    Duration::from_secs(30),
                )
                .await
                .expect("concurrent set-if-absent should complete")
        }));
    }
    let mut created = 0;
    for task in tasks {
        if task.await.expect("set-if-absent task should join") {
            created += 1;
        }
    }
    assert_eq!(
        created, 1,
        "exactly one concurrent caller may create the key"
    );
    assert!(runtime
        .kv_get(concurrent_key)
        .await
        .expect("winning value should be readable")
        .is_some());
}
