use super::*;

#[tokio::test]
async fn ordered_pending_bypasses_lifecycle_queue_append_failure() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        lifecycle_enqueue_delay_ms: 0,
        retry_deferred_lifecycle_events: false,
        stream_key: "usage:events:test:lifecycle-failure".to_string(),
        consumer_group: "usage_consumers_test_lifecycle_failure".to_string(),
        consumer_block_ms: 1,
        enqueue_retry_initial_backoff_ms: 1,
        enqueue_retry_max_backoff_ms: 5,
        enqueue_retry_buffer_capacity: 16,
        enqueue_retry_workers: 1,
        ..UsageRuntimeConfig::default()
    };
    let inner_queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let flaky_queue: Arc<dyn RuntimeQueueStore> = Arc::new(FlakyAppendQueueStore::new(
        Arc::clone(&inner_queue),
        usize::MAX,
    ));
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: flaky_queue,
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-lifecycle-queue-failure-1".to_string(),
        candidate_id: Some("cand-lifecycle-queue-failure-1".to_string()),
        provider_name: Some("openai".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"model": "gpt-5"})),
        stream: false,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };

    runtime.record_pending(&store, build_lifecycle_usage_seed(&plan, None));
    sleep(Duration::from_millis(50)).await;

    let records = store.records.lock().expect("records lock");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].status, "pending");
    drop(records);
    assert_eq!(
        runtime.metrics_snapshot().lifecycle_enqueue_failed_total,
        0,
        "ordered pending persistence should not attempt the lifecycle queue"
    );
}

#[tokio::test]
async fn lifecycle_enqueue_failure_opens_short_circuit() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        retry_deferred_lifecycle_events: false,
        stream_key: "usage:events:test:lifecycle-circuit".to_string(),
        consumer_group: "usage_consumers_test_lifecycle_circuit".to_string(),
        consumer_block_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let inner_queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let flaky_queue = Arc::new(FlakyAppendQueueStore::new(
        Arc::clone(&inner_queue),
        usize::MAX,
    ));
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: flaky_queue.clone(),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    for index in 0..10 {
        let event = UsageEvent::new(
            UsageEventType::Pending,
            format!("req-lifecycle-circuit-{index}"),
            UsageEventData {
                provider_name: "openai".to_string(),
                model: "gpt-5".to_string(),
                ..UsageEventData::default()
            },
        );
        runtime.enqueue_lifecycle_event(&store, event).await;
    }

    assert_eq!(
        flaky_queue.append_attempts.load(Ordering::Acquire),
        1,
        "lifecycle enqueue circuit should prevent repeated Redis appends after a failure"
    );
    let snapshot = runtime.metrics_snapshot();
    assert_eq!(
        snapshot.lifecycle_enqueue_failed_total, 1,
        "first append failure should open the lifecycle enqueue circuit"
    );
    assert_eq!(
        snapshot.lifecycle_enqueue_deferred_dropped_total, 10,
        "the failed primary event and circuit-deferred events should be counted as dropped"
    );
    assert_eq!(
        snapshot.enqueue_retry_scheduled_total, 0,
        "default lifecycle overload policy must not schedule local enqueue retries"
    );
    assert!(
        store.records.lock().expect("records lock").is_empty(),
        "lifecycle enqueue circuit must not fall back to direct DB writes"
    );
}

#[tokio::test]
async fn lifecycle_deferred_retry_can_be_enabled() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        retry_deferred_lifecycle_events: true,
        stream_key: "usage:events:test:lifecycle-deferred-retry".to_string(),
        consumer_group: "usage_consumers_test_lifecycle_deferred_retry".to_string(),
        consumer_block_ms: 1,
        enqueue_retry_initial_backoff_ms: 1,
        enqueue_retry_max_backoff_ms: 5,
        enqueue_retry_buffer_capacity: 16,
        enqueue_retry_workers: 1,
        ..UsageRuntimeConfig::default()
    };
    let inner_queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let flaky_queue = Arc::new(FlakyAppendQueueStore::new(Arc::clone(&inner_queue), 1));
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: flaky_queue,
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");

    runtime
        .enqueue_lifecycle_event(
            &store,
            UsageEvent::new(
                UsageEventType::Pending,
                "req-lifecycle-deferred-retry-open",
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;
    runtime
        .enqueue_lifecycle_event(
            &store,
            UsageEvent::new(
                UsageEventType::Pending,
                "req-lifecycle-deferred-retry-scheduled",
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;

    let snapshot = runtime.metrics_snapshot();
    assert_eq!(snapshot.lifecycle_enqueue_deferred_retry_total, 2);
    assert_eq!(snapshot.lifecycle_enqueue_deferred_dropped_total, 0);
    assert_eq!(
        snapshot.enqueue_retry_scheduled_total, 2,
        "the initial append failure and the circuit-deferred event should both retry"
    );
}

#[tokio::test]
async fn lifecycle_retry_buffer_full_drops_without_waiting_for_capacity() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        enqueue_retry_buffer_capacity: 1,
        enqueue_retry_workers: 1,
        ..UsageRuntimeConfig::default()
    };
    let runner: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let queue = UsageQueue::new(runner, config.clone()).expect("usage queue should build");
    let (sender, _receiver) = mpsc::channel(1);
    let dispatcher = UsageEnqueueRetryDispatcher {
        senders: vec![sender],
        metrics: Arc::new(Default::default()),
    };
    let event = |request_id: &str| {
        UsageEvent::new(
            UsageEventType::Streaming,
            request_id,
            UsageEventData {
                provider_name: "openai".to_string(),
                model: "gpt-5".to_string(),
                first_byte_time_ms: Some(12),
                ..UsageEventData::default()
            },
        )
    };

    assert!(dispatcher.schedule(
        queue.clone(),
        event("req-lifecycle-retry-buffer-fill"),
        "lifecycle",
        DataLayerError::Redis("forced failure".to_string()),
    ));
    let started_at = std::time::Instant::now();
    let accepted = dispatcher.schedule(
        queue,
        event("req-lifecycle-retry-buffer-overflow"),
        "lifecycle",
        DataLayerError::Redis("forced failure".to_string()),
    );
    assert!(
        started_at.elapsed() < Duration::from_millis(50),
        "retry submission must remain non-blocking"
    );
    assert!(!accepted);
    assert_eq!(dispatcher.scheduled_total(), 1);
    assert_eq!(dispatcher.pending(), 1);
    assert_eq!(dispatcher.closed_or_unavailable_total(), 1);
}
