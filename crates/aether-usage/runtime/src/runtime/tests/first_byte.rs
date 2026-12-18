use super::*;

#[tokio::test]
async fn first_byte_batch_panic_rolls_back_marker_admission() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        worker_record_concurrency_limit: Some(1),
        enqueue_retry_buffer_capacity: 1,
        ..UsageRuntimeConfig::default()
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let request_id = "req-first-byte-marker-panic";
    let generation = runtime
        .lifecycle_coalescer
        .mark_first_byte(request_id)
        .await
        .expect("first-byte marker should be admitted");
    let record = crate::build_upsert_usage_record_from_event(&UsageEvent::new(
        UsageEventType::Streaming,
        request_id,
        UsageEventData {
            provider_name: "openai".to_string(),
            model: "gpt-5".to_string(),
            first_byte_time_ms: Some(12),
            ..UsageEventData::default()
        },
    ))
    .expect("first-byte record should build");

    runtime
        .first_byte_persistence
        .dispatch(Box::new(PanickingFirstBytePersistenceItem {
            _marker_guard: super::super::first_byte::FirstByteMarkerGuard::new(
                Arc::clone(&runtime.lifecycle_coalescer),
                request_id.to_string(),
                generation,
            ),
            record,
        }))
        .await;

    timeout(Duration::from_secs(1), async {
        while runtime
            .first_byte_persistence
            .state
            .pending
            .load(Ordering::Acquire)
            != 0
            || runtime.lifecycle_coalescer.admission.available_permits() != 1
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("a panicked first-byte batch should release marker admission");
    assert!(!runtime.lifecycle_coalescer.shards
        [runtime.lifecycle_coalescer.shard_index(request_id)]
    .entries
    .lock()
    .await
    .contains_key(request_id));
    assert!(
        runtime
            .lifecycle_coalescer
            .mark_first_byte("req-first-byte-after-panic")
            .await
            .is_some(),
        "new first-byte work should be admitted after panic cleanup"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn non_batch_first_byte_writes_use_configured_bounded_concurrency() {
    const CONCURRENCY: usize = 16;
    const REQUESTS: usize = CONCURRENCY;

    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        worker_record_concurrency_limit: Some(CONCURRENCY),
        enqueue_retry_buffer_capacity: REQUESTS * 2,
        ..UsageRuntimeConfig::default()
    };
    let store = AdmissionBlockedUsageStore {
        release_writes: Arc::new(tokio::sync::Semaphore::new(0)),
        writes_in_flight: Arc::new(AtomicUsize::new(0)),
        max_writes_in_flight: Arc::new(AtomicUsize::new(0)),
        writes_completed: Arc::new(AtomicUsize::new(0)),
    };
    assert!(!UsageRecordWriter::supports_first_byte_usage_batch(&store));
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");

    for index in 0..REQUESTS {
        let request_id = format!("req-non-batch-first-byte-{index}");
        let seed = build_lifecycle_usage_seed(&terminal_test_plan(&request_id), None);
        runtime.record_stream_started(
            &store,
            &seed,
            200,
            Some(&ExecutionTelemetry {
                ttfb_ms: Some(12),
                elapsed_ms: Some(20),
                upstream_bytes: Some(1),
            }),
        );
    }

    timeout(Duration::from_secs(2), async {
        while store.max_writes_in_flight.load(Ordering::Acquire) != CONCURRENCY {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("non-batch first-byte writes should fill configured concurrency");
    assert_eq!(store.writes_in_flight.load(Ordering::Acquire), CONCURRENCY);
    assert_eq!(
        runtime
            .worker_record_gate
            .as_ref()
            .expect("record gate should be configured")
            .max_in_flight(),
        CONCURRENCY
    );

    store.release_writes.add_permits(REQUESTS);
    timeout(Duration::from_secs(2), async {
        loop {
            let snapshot = runtime.metrics_snapshot();
            if store.writes_completed.load(Ordering::Acquire) == REQUESTS
                && snapshot.lifecycle_submission_pending == 0
                && snapshot.ordered_lifecycle_pending == 0
                && snapshot.first_byte_persistence_pending == 0
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("non-batch first-byte writes should drain after release");
    assert_eq!(store.writes_in_flight.load(Ordering::Acquire), 0);
    assert_eq!(
        store.max_writes_in_flight.load(Ordering::Acquire),
        CONCURRENCY
    );
}

#[tokio::test]
async fn first_byte_dispatcher_batches_records_for_one_writer() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        worker_record_concurrency_limit: Some(4),
        stream_key: "usage:events:test:first-byte-batch".to_string(),
        consumer_group: "usage_consumers_test_first_byte_batch".to_string(),
        consumer_block_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let queue_runner: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let store = BatchingQueueUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: queue_runner,
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");

    for index in 0..32 {
        runtime
            .enqueue_or_write_lifecycle(
                &store,
                UsageEvent::new(
                    UsageEventType::Streaming,
                    format!("req-first-byte-batch-{index}"),
                    UsageEventData {
                        provider_name: "openai".to_string(),
                        model: "gpt-5".to_string(),
                        status_code: Some(200),
                        first_byte_time_ms: Some(12 + index as u64),
                        ..UsageEventData::default()
                    },
                ),
            )
            .await;
    }

    timeout(Duration::from_secs(2), async {
        loop {
            let snapshot = runtime.metrics_snapshot();
            if snapshot.first_byte_persistence_pending == 0
                && snapshot.first_byte_persistence_direct_succeeded_total == 32
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("first-byte batch dispatcher should drain");

    let records = store.records.lock().expect("records lock");
    assert_eq!(records.len(), 32);
    let snapshot = runtime.metrics_snapshot();
    assert!(snapshot.first_byte_persistence_batch_flush_total >= 1);
    assert_eq!(snapshot.first_byte_persistence_batch_records_total, 32);
    assert!(snapshot.first_byte_persistence_max_batch_size >= 2);
    assert_eq!(snapshot.first_byte_persistence_batch_failed_total, 0);
}

#[tokio::test]
async fn stream_started_direct_with_first_byte_bypasses_queue_backlog_and_lifecycle_delay() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        lifecycle_enqueue_delay_ms: 30,
        stream_key: "usage:events:test:stream-direct-delay".to_string(),
        consumer_group: "usage_consumers_test_stream_direct_delay".to_string(),
        consumer_block_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let queue_runner: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let queue = UsageQueue::new(Arc::clone(&queue_runner), config.clone())
        .expect("usage queue should build");
    queue
        .ensure_consumer_group()
        .await
        .expect("consumer group should initialize");
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: queue_runner,
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-stream-direct-delay".to_string(),
        candidate_id: Some("cand-stream-direct-delay".to_string()),
        provider_name: Some("openai".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/chat/completions".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"model": "gpt-5"})),
        stream: true,
        client_api_format: "openai:chat".to_string(),
        provider_api_format: "openai:chat".to_string(),
        model_name: Some("gpt-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let lifecycle_seed = build_lifecycle_usage_seed(&plan, None);

    runtime
        .record_stream_started_direct(
            &store,
            &lifecycle_seed,
            200,
            Some(&ExecutionTelemetry {
                ttfb_ms: Some(12),
                elapsed_ms: Some(34),
                upstream_bytes: Some(56),
            }),
        )
        .await;

    timeout(Duration::from_secs(1), async {
        while store.records.lock().expect("records lock").is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("first-byte transition should be persisted directly");
    {
        let records = store.records.lock().expect("records lock");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].request_id, "req-stream-direct-delay");
        assert_eq!(records[0].status, "streaming");
        assert_eq!(records[0].first_byte_time_ms, Some(12));
    }

    sleep(Duration::from_millis(60)).await;
    let queued = queue
        .read_group("usage-test-consumer-stream-direct-delay-after-wait")
        .await
        .expect("queue read should succeed");
    assert!(
        queued.is_empty(),
        "a successful first-byte fast-path write must bypass the ordinary queue"
    );
    let snapshot = runtime.metrics_snapshot();
    assert_eq!(snapshot.first_byte_persistence_pending, 0);
    assert_eq!(snapshot.first_byte_persistence_direct_succeeded_total, 1);
    assert_eq!(snapshot.first_byte_persistence_direct_failed_total, 0);
}

#[tokio::test]
async fn stream_started_without_first_byte_keeps_lifecycle_delay() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        lifecycle_enqueue_delay_ms: 30,
        stream_key: "usage:events:test:stream-no-first-byte-delay".to_string(),
        consumer_group: "usage_consumers_test_stream_no_first_byte_delay".to_string(),
        consumer_block_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let queue_runner: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let queue = UsageQueue::new(Arc::clone(&queue_runner), config.clone())
        .expect("usage queue should build");
    queue
        .ensure_consumer_group()
        .await
        .expect("consumer group should initialize");
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: queue_runner,
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let event = UsageEvent::new(
        UsageEventType::Streaming,
        "req-stream-no-first-byte-delay",
        UsageEventData {
            provider_name: "openai".to_string(),
            model: "gpt-5".to_string(),
            status_code: Some(200),
            first_byte_time_ms: None,
            ..UsageEventData::default()
        },
    );

    runtime.enqueue_or_write_lifecycle(&store, event).await;

    let immediate = queue
        .read_group("usage-test-consumer-stream-no-first-byte-immediate")
        .await
        .expect("queue read should succeed");
    assert!(
        immediate.is_empty(),
        "pre-first-byte streaming event should still be coalesced"
    );

    sleep(Duration::from_millis(60)).await;
    let entries = queue
        .read_group("usage-test-consumer-stream-no-first-byte-delayed")
        .await
        .expect("queue read should succeed");
    assert_eq!(entries.len(), 1);
    let event = UsageEvent::from_stream_fields(&entries[0].fields)
        .expect("queued usage event should parse");
    assert_eq!(event.request_id, "req-stream-no-first-byte-delay");
    assert_eq!(event.event_type, UsageEventType::Streaming);
    assert_eq!(event.data.first_byte_time_ms, None);
}

#[tokio::test]
async fn first_byte_transition_supersedes_delayed_pending_event() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        lifecycle_enqueue_delay_ms: 40,
        stream_key: "usage:events:test:first-byte-supersedes-pending".to_string(),
        consumer_group: "usage_consumers_test_first_byte_supersedes_pending".to_string(),
        consumer_block_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let queue_runner: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let queue = UsageQueue::new(Arc::clone(&queue_runner), config.clone())
        .expect("usage queue should build");
    queue
        .ensure_consumer_group()
        .await
        .expect("consumer group should initialize");
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: queue_runner,
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");

    runtime
        .enqueue_or_write_lifecycle(
            &store,
            UsageEvent::new(
                UsageEventType::Pending,
                "req-first-byte-supersedes-pending",
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;
    runtime
        .enqueue_or_write_lifecycle(
            &store,
            UsageEvent::new(
                UsageEventType::Streaming,
                "req-first-byte-supersedes-pending",
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    status_code: Some(200),
                    first_byte_time_ms: Some(12),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;

    timeout(Duration::from_secs(1), async {
        while store.records.lock().expect("records lock").is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("first-byte transition should be persisted directly");
    {
        let records = store.records.lock().expect("records lock");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].status, "streaming");
        assert_eq!(records[0].first_byte_time_ms, Some(12));
    }

    sleep(Duration::from_millis(80)).await;
    let delayed = queue
        .read_group("usage-test-consumer-first-byte-after-delay")
        .await
        .expect("queue read should succeed");
    assert!(
        delayed.is_empty(),
        "the delayed pending event must not overwrite the first-byte transition"
    );
}

#[tokio::test]
async fn first_byte_transition_uses_queue_when_node_has_no_usage_writer() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        lifecycle_enqueue_delay_ms: 1_000,
        stream_key: "usage:events:test:first-byte-queue-only-node".to_string(),
        consumer_group: "usage_consumers_test_first_byte_queue_only_node".to_string(),
        consumer_block_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let queue_runner: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let queue = UsageQueue::new(Arc::clone(&queue_runner), config.clone())
        .expect("usage queue should build");
    queue
        .ensure_consumer_group()
        .await
        .expect("consumer group should initialize");
    let upsert_attempts = Arc::new(AtomicUsize::new(0));
    let store = QueueOnlyUsageStore {
        queue: queue_runner,
        upsert_attempts: Arc::clone(&upsert_attempts),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");

    runtime
        .enqueue_or_write_lifecycle(
            &store,
            UsageEvent::new(
                UsageEventType::Streaming,
                "req-first-byte-queue-only-node",
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    status_code: Some(200),
                    first_byte_time_ms: Some(12),
                    request_metadata: Some(json!({
                        "trace_id": "trace-queue-only-first-byte",
                        "billing_snapshot": {"source": "original-event"}
                    })),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;

    let entries = timeout(Duration::from_secs(1), async {
        loop {
            let entries = queue
                .read_group("usage-test-consumer-first-byte-queue-only-node")
                .await
                .expect("queue read should succeed");
            if !entries.is_empty() {
                break entries;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("first-byte transition should be queued");
    assert_eq!(entries.len(), 1);
    let event = UsageEvent::from_stream_fields(&entries[0].fields)
        .expect("queued usage event should parse");
    assert_eq!(event.event_type, UsageEventType::Streaming);
    assert_eq!(
        event.data.request_metadata,
        Some(json!({
            "trace_id": "trace-queue-only-first-byte",
            "billing_snapshot": {"source": "original-event"}
        })),
        "queue-only nodes must preserve the original lifecycle event"
    );
    assert_eq!(upsert_attempts.load(Ordering::Acquire), 0);
    let snapshot = runtime.metrics_snapshot();
    assert_eq!(snapshot.first_byte_persistence_pending, 0);
    assert_eq!(snapshot.first_byte_persistence_fallback_accepted_total, 1);
    assert_eq!(snapshot.first_byte_persistence_fallback_failed_total, 0);
}

#[tokio::test]
async fn terminal_cancellation_drops_buffered_first_byte_write() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        worker_record_concurrency_limit: Some(1),
        stream_key: "usage:events:test:first-byte-terminal-cancel".to_string(),
        consumer_group: "usage_consumers_test_first_byte_terminal_cancel".to_string(),
        consumer_block_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let queue_runner: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let write_started = Arc::new(tokio::sync::Notify::new());
    let release_writes = Arc::new(tokio::sync::Notify::new());
    let writes_completed = Arc::new(AtomicUsize::new(0));
    let store = BlockingWriteQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: queue_runner,
        write_started: Arc::clone(&write_started),
        release_writes: Arc::clone(&release_writes),
        writes_completed: Arc::clone(&writes_completed),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let first_write_started = write_started.notified();

    let streaming_event = |request_id| {
        UsageEvent::new(
            UsageEventType::Streaming,
            request_id,
            UsageEventData {
                provider_name: "openai".to_string(),
                model: "gpt-5".to_string(),
                status_code: Some(200),
                first_byte_time_ms: Some(12),
                ..UsageEventData::default()
            },
        )
    };
    runtime
        .enqueue_or_write_lifecycle(&store, streaming_event("req-first-byte-blocking"))
        .await;
    timeout(Duration::from_secs(1), first_write_started)
        .await
        .expect("first fast-path write should start");
    runtime
        .enqueue_or_write_lifecycle(&store, streaming_event("req-first-byte-cancelled"))
        .await;
    runtime
        .lifecycle_coalescer
        .cancel("req-first-byte-cancelled")
        .await;
    release_writes.notify_one();
    timeout(Duration::from_secs(1), async {
        while writes_completed.load(Ordering::Acquire) != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("first fast-path write should finish");
    sleep(Duration::from_millis(50)).await;
    assert_eq!(writes_completed.load(Ordering::Acquire), 1);
    let snapshot = runtime.metrics_snapshot();
    assert_eq!(snapshot.first_byte_persistence_pending, 0);
    assert_eq!(snapshot.first_byte_persistence_cancelled_total, 1);
}
