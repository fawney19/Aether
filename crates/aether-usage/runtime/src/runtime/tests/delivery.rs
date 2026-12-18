use super::*;

#[tokio::test]
async fn queued_terminal_keeps_inflight_first_byte_persistence_alive() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        queue_lifecycle_events: true,
        stream_key: "usage:events:test:first-byte-queued-terminal".to_string(),
        consumer_group: "usage_consumers_test_first_byte_queued_terminal".to_string(),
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
    let request_id = "req-first-byte-queued-terminal";

    runtime
        .enqueue_or_write_lifecycle(
            &store,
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
            ),
        )
        .await;
    timeout(Duration::from_secs(1), write_started.notified())
        .await
        .expect("first-byte write should start");

    runtime
        .enqueue_or_write_terminal(
            &store,
            UsageEvent::new(
                UsageEventType::Completed,
                request_id,
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    status_code: Some(200),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;
    release_writes.notify_one();

    timeout(Duration::from_secs(1), async {
        while writes_completed.load(Ordering::Acquire) != 1
            || runtime
                .metrics_snapshot()
                .first_byte_persistence_direct_succeeded_total
                != 1
            || runtime.metrics_snapshot().first_byte_persistence_pending != 0
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("queued terminal must not cancel the in-flight first-byte write");
    assert_eq!(
        runtime
            .metrics_snapshot()
            .first_byte_persistence_direct_succeeded_total,
        1
    );
    let entries = queue
        .read_group("usage-test-first-byte-queued-terminal")
        .await
        .expect("queued terminal should be readable");
    assert_eq!(entries.len(), 1);
    let event =
        UsageEvent::from_stream_fields(&entries[0].fields).expect("queued terminal should parse");
    assert_eq!(event.event_type, UsageEventType::Completed);
}

#[tokio::test]
async fn first_byte_append_failure_is_retried_locally() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        lifecycle_enqueue_delay_ms: 1_000,
        retry_deferred_lifecycle_events: true,
        stream_key: "usage:events:test:first-byte-retry".to_string(),
        consumer_group: "usage_consumers_test_first_byte_retry".to_string(),
        consumer_block_ms: 1,
        enqueue_retry_initial_backoff_ms: 1,
        enqueue_retry_max_backoff_ms: 5,
        enqueue_retry_buffer_capacity: 16,
        enqueue_retry_workers: 1,
        ..UsageRuntimeConfig::default()
    };
    let inner_queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let queue = UsageQueue::new(Arc::clone(&inner_queue), config.clone())
        .expect("usage queue should build");
    queue
        .ensure_consumer_group()
        .await
        .expect("consumer group should initialize");
    let flaky_queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(FlakyAppendQueueStore::new(Arc::clone(&inner_queue), 1).with_append_delay_ms(200));
    let upsert_attempts = Arc::new(AtomicUsize::new(0));
    let store = FailingWriteQueueConfiguredUsageStore {
        queue: flaky_queue,
        upsert_attempts: Arc::clone(&upsert_attempts),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let request_metadata = json!({
        "trace_id": "trace-first-byte-retry",
        "upstream_is_stream": true,
        "billing_snapshot": {"status": "pending", "source": "full-event"},
        "stage_timings_ms": {"planning": 7}
    });

    timeout(
        Duration::from_millis(100),
        runtime.enqueue_or_write_lifecycle(
            &store,
            UsageEvent::new(
                UsageEventType::Streaming,
                "req-first-byte-retry",
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    status_code: Some(200),
                    first_byte_time_ms: Some(12),
                    request_headers: Some(json!({"x-request-id": "full-event"})),
                    request_body: Some(json!({"messages": [{"content": "hello"}]})),
                    request_body_state: Some(UsageBodyCaptureState::Inline),
                    provider_request_headers: Some(json!({"x-provider": "full-event"})),
                    provider_request_body: Some(json!({"model": "gpt-5"})),
                    provider_request_body_state: Some(UsageBodyCaptureState::Inline),
                    response_headers: Some(json!({"content-type": "text/event-stream"})),
                    response_body_state: Some(UsageBodyCaptureState::Unavailable),
                    request_metadata: Some(request_metadata.clone()),
                    ..UsageEventData::default()
                },
            ),
        ),
    )
    .await
    .expect("first-byte submission must not wait for the Redis append");

    wait_for_enqueue_dispatcher_to_drain(&runtime, 1).await;
    assert_eq!(upsert_attempts.load(Ordering::Acquire), 1);
    let snapshot = runtime.metrics_snapshot();
    assert_eq!(snapshot.first_byte_persistence_batch_failed_total, 1);
    assert_eq!(snapshot.first_byte_persistence_direct_failed_total, 1);
    let entries = queue
        .read_group("usage-test-consumer-first-byte-retry")
        .await
        .expect("queue read should succeed");
    assert_eq!(entries.len(), 1);
    let event = UsageEvent::from_stream_fields(&entries[0].fields)
        .expect("queued usage event should parse");
    assert_eq!(event.event_type, UsageEventType::Streaming);
    assert_eq!(event.data.first_byte_time_ms, Some(12));
    assert_eq!(
        event.data.request_headers,
        Some(json!({"x-request-id": "full-event"}))
    );
    assert_eq!(
        event.data.request_body,
        Some(json!({"messages": [{"content": "hello"}]}))
    );
    assert_eq!(
        event.data.request_body_state,
        Some(UsageBodyCaptureState::Inline)
    );
    assert_eq!(
        event.data.provider_request_headers,
        Some(json!({"x-provider": "full-event"}))
    );
    assert_eq!(
        event.data.provider_request_body,
        Some(json!({"model": "gpt-5"}))
    );
    assert_eq!(
        event.data.provider_request_body_state,
        Some(UsageBodyCaptureState::Inline)
    );
    assert_eq!(
        event.data.response_headers,
        Some(json!({"content-type": "text/event-stream"}))
    );
    assert_eq!(
        event.data.response_body_state,
        Some(UsageBodyCaptureState::Unavailable)
    );
    assert_eq!(event.data.request_metadata, Some(request_metadata));
}

#[tokio::test]
async fn direct_terminal_event_cancels_delayed_lifecycle_enqueue() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        lifecycle_enqueue_delay_ms: 50,
        stream_key: "usage:events:test:direct-terminal-cancel".to_string(),
        consumer_group: "usage_consumers_test_direct_terminal_cancel".to_string(),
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
                "req-direct-terminal-cancel",
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;
    runtime
        .record_terminal_event_direct(
            &store,
            UsageEvent::new(
                UsageEventType::Completed,
                "req-direct-terminal-cancel",
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    total_tokens: Some(12),
                    status_code: Some(200),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;

    sleep(Duration::from_millis(80)).await;
    let entries = queue
        .read_group("usage-test-consumer-direct-terminal-cancel")
        .await
        .expect("queue read should succeed");
    assert!(
        entries.is_empty(),
        "direct terminal usage should cancel delayed lifecycle queue writes"
    );
    let records = store.records.lock().expect("records lock");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].request_id, "req-direct-terminal-cancel");
    assert_eq!(records[0].status, "completed");
}
