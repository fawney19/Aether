use super::*;

#[tokio::test]
async fn pending_usage_is_persisted_before_later_lifecycle_events() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        stream_key: "usage:events:test:pending".to_string(),
        consumer_group: "usage_consumers_test_pending".to_string(),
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
        request_id: "req-lifecycle-queue-pending-1".to_string(),
        candidate_id: Some("cand-lifecycle-queue-pending-1".to_string()),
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

    timeout(Duration::from_secs(1), async {
        while store.records.lock().expect("records lock").is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("pending lifecycle usage should be persisted");

    {
        let records = store.records.lock().expect("records lock");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].request_id, "req-lifecycle-queue-pending-1");
        assert_eq!(records[0].status, "pending");
    }
    assert!(
        queue
            .read_group("usage-test-consumer")
            .await
            .expect("queue read should succeed")
            .is_empty(),
        "ordered pending persistence should not leave a duplicate queue event"
    );
}

#[tokio::test]
async fn lifecycle_submission_persists_pending_before_first_byte_streaming() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        worker_record_concurrency_limit: Some(1),
        stream_key: "usage:events:test:ordered-pending-streaming".to_string(),
        consumer_group: "usage_consumers_test_ordered_pending_streaming".to_string(),
        consumer_block_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default())),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-ordered-pending-streaming".to_string(),
        candidate_id: Some("cand-ordered-pending-streaming".to_string()),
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
    let seed = build_lifecycle_usage_seed(&plan, None);

    runtime.record_pending(&store, seed.clone());
    runtime.record_stream_started(
        &store,
        &seed,
        200,
        Some(&ExecutionTelemetry {
            ttfb_ms: Some(12),
            elapsed_ms: Some(34),
            upstream_bytes: Some(56),
        }),
    );

    timeout(Duration::from_secs(1), async {
        while store.records.lock().expect("records lock").len() < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("pending and streaming lifecycle writes should complete");

    let records = store.records.lock().expect("records lock");
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].status, "pending");
    assert_eq!(records[1].status, "streaming");
    assert_eq!(records[1].first_byte_time_ms, Some(12));
}

#[tokio::test]
async fn duplicate_first_byte_releases_ordered_barrier_for_terminal() {
    const CAPACITY: usize = 8;

    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        worker_record_concurrency_limit: Some(1),
        enqueue_retry_buffer_capacity: CAPACITY,
        ..UsageRuntimeConfig::default()
    };
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default())),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let request_id = "req-duplicate-first-byte-terminal";
    let seed = build_lifecycle_usage_seed(&terminal_test_plan(request_id), None);
    let telemetry = ExecutionTelemetry {
        ttfb_ms: Some(12),
        elapsed_ms: Some(20),
        upstream_bytes: Some(1),
    };

    runtime.record_stream_started(&store, &seed, 200, Some(&telemetry));
    timeout(Duration::from_secs(1), async {
        loop {
            let snapshot = runtime.metrics_snapshot();
            if store.records.lock().expect("records lock").len() == 1
                && snapshot.lifecycle_submission_pending == 0
                && snapshot.first_byte_persistence_pending == 0
                && snapshot.ordered_lifecycle_pending == 0
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the first first-byte transition should complete");

    runtime.record_stream_started(&store, &seed, 200, Some(&telemetry));
    timeout(
        Duration::from_secs(1),
        runtime.record_terminal_event_direct(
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
        ),
    )
    .await
    .expect("a duplicate first-byte marker must release the terminal barrier");

    {
        let records = store.records.lock().expect("records lock");
        assert_eq!(
            records.len(),
            2,
            "the duplicate first byte must be coalesced"
        );
        assert_eq!(records[0].status, "streaming");
        assert_eq!(records[1].status, "completed");
    }

    // The terminal persistence notification can arrive before the submission
    // dispatcher accounts for its completed task and releases admission.
    timeout(Duration::from_secs(1), async {
        loop {
            let snapshot = runtime.metrics_snapshot();
            if snapshot.lifecycle_submission_pending == 0
                && snapshot.first_byte_persistence_pending == 0
                && snapshot.ordered_lifecycle_pending == 0
                && runtime
                    .lifecycle_submission
                    .state
                    .admission
                    .available_permits()
                    == CAPACITY
            {
                break;
            }
            sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("duplicate first-byte submission accounting should drain");

    let snapshot = runtime.metrics_snapshot();
    assert_eq!(snapshot.lifecycle_submission_pending, 0);
    assert_eq!(snapshot.first_byte_persistence_pending, 0);
    assert_eq!(snapshot.ordered_lifecycle_pending, 0);
    assert_eq!(
        runtime
            .lifecycle_submission
            .state
            .admission
            .available_permits(),
        CAPACITY
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn direct_terminal_holds_ordered_slot_until_persistence_finishes() {
    let config = UsageRuntimeConfig {
        enabled: true,
        worker_record_concurrency_limit: Some(2),
        terminal_submission_max_in_flight: 2,
        enqueue_retry_buffer_capacity: 8,
        ..UsageRuntimeConfig::default()
    };
    let store = AdmissionBlockedUsageStore {
        release_writes: Arc::new(tokio::sync::Semaphore::new(0)),
        writes_in_flight: Arc::new(AtomicUsize::new(0)),
        max_writes_in_flight: Arc::new(AtomicUsize::new(0)),
        writes_completed: Arc::new(AtomicUsize::new(0)),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let request_id = "req-direct-terminal-ordering";
    let direct_runtime = runtime.clone();
    let direct_store = store.clone();
    let direct_terminal = tokio::spawn(async move {
        direct_runtime
            .record_terminal_event_direct(
                &direct_store,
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
    });
    timeout(Duration::from_secs(1), async {
        while store.writes_in_flight.load(Ordering::Acquire) != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the direct terminal write should start");

    runtime.record_pending(
        &store,
        build_lifecycle_usage_seed(&terminal_test_plan(request_id), None),
    );
    timeout(Duration::from_secs(1), async {
        while runtime.metrics_snapshot().ordered_lifecycle_pending != 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the later pending phase should queue behind the direct terminal");
    sleep(Duration::from_millis(25)).await;
    assert_eq!(store.writes_in_flight.load(Ordering::Acquire), 1);
    assert_eq!(store.max_writes_in_flight.load(Ordering::Acquire), 1);
    assert_eq!(store.writes_completed.load(Ordering::Acquire), 0);

    store.release_writes.add_permits(1);
    timeout(Duration::from_secs(1), direct_terminal)
        .await
        .expect("the direct terminal caller should finish after persistence")
        .expect("the direct terminal task should not panic");
    timeout(Duration::from_secs(1), async {
        while store.writes_completed.load(Ordering::Acquire) != 1
            || store.writes_in_flight.load(Ordering::Acquire) != 1
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the queued pending write should start only after terminal persistence");

    store.release_writes.add_permits(1);
    timeout(Duration::from_secs(1), async {
        loop {
            let snapshot = runtime.metrics_snapshot();
            if store.writes_completed.load(Ordering::Acquire) == 2
                && snapshot.ordered_lifecycle_pending == 0
                && snapshot.lifecycle_submission_pending == 0
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the queued pending phase should drain after its write resumes");
    assert_eq!(store.max_writes_in_flight.load(Ordering::Acquire), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn terminal_lifecycle_admission_bounds_resident_work_and_backpressures_excess() {
    const CAPACITY: usize = 40;
    const TOTAL: usize = CAPACITY + 8;

    let config = UsageRuntimeConfig {
        enabled: true,
        worker_record_concurrency_limit: Some(CAPACITY),
        terminal_submission_max_in_flight: CAPACITY as u64,
        enqueue_retry_buffer_capacity: CAPACITY,
        ..UsageRuntimeConfig::default()
    };
    let store = AdmissionBlockedUsageStore {
        release_writes: Arc::new(tokio::sync::Semaphore::new(0)),
        writes_in_flight: Arc::new(AtomicUsize::new(0)),
        max_writes_in_flight: Arc::new(AtomicUsize::new(0)),
        writes_completed: Arc::new(AtomicUsize::new(0)),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let mut submissions = Vec::with_capacity(TOTAL);

    for index in 0..TOTAL {
        let runtime = runtime.clone();
        let store = store.clone();
        submissions.push(tokio::spawn(async move {
            runtime
                .submit_terminal_event(
                    &store,
                    UsageEvent::new(
                        UsageEventType::Completed,
                        format!("req-terminal-admission-{index}"),
                        UsageEventData {
                            provider_name: "openai".to_string(),
                            model: "gpt-5".to_string(),
                            status_code: Some(200),
                            ..UsageEventData::default()
                        },
                    ),
                )
                .await;
        }));
    }

    timeout(Duration::from_secs(2), async {
        loop {
            let finished = submissions
                .iter()
                .filter(|submission| submission.is_finished())
                .count();
            if finished == CAPACITY
                && store.writes_in_flight.load(Ordering::Acquire) == CAPACITY
                && runtime
                    .lifecycle_submission
                    .state
                    .admission
                    .available_permits()
                    == 0
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the hard lifecycle bound should backpressure excess terminal calls");

    let saturated = runtime.metrics_snapshot();
    assert_eq!(
        submissions
            .iter()
            .filter(|submission| submission.is_finished())
            .count(),
        CAPACITY,
        "only admitted callers may return while persistence is blocked"
    );
    assert!(saturated.lifecycle_submission_pending <= CAPACITY);
    assert!(saturated.ordered_lifecycle_pending <= CAPACITY);
    assert!(saturated.terminal_submission_pending <= CAPACITY);
    assert!(saturated.terminal_submission_in_flight <= CAPACITY);
    assert_eq!(saturated.ordered_lifecycle_pending, CAPACITY);
    assert_eq!(saturated.terminal_submission_pending, CAPACITY);
    assert_eq!(
        store.max_writes_in_flight.load(Ordering::Acquire),
        CAPACITY,
        "configured workers should still execute independently up to the hard bound"
    );

    store.release_writes.add_permits(TOTAL);
    timeout(Duration::from_secs(2), async {
        for submission in submissions {
            submission
                .await
                .expect("terminal admission task should not panic");
        }
    })
    .await
    .expect("all backpressured terminal callers should recover after persistence resumes");
    timeout(Duration::from_secs(2), async {
        loop {
            let snapshot = runtime.metrics_snapshot();
            if store.writes_completed.load(Ordering::Acquire) == TOTAL
                && snapshot.lifecycle_submission_pending == 0
                && snapshot.ordered_lifecycle_pending == 0
                && snapshot.terminal_submission_pending == 0
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("all admitted lifecycle work should drain after recovery");

    let recovered = runtime.metrics_snapshot();
    assert!(recovered.lifecycle_submission_max_pending <= CAPACITY);
    assert!(recovered.ordered_lifecycle_max_pending <= CAPACITY);
    assert!(recovered.terminal_submission_max_pending <= CAPACITY);
    assert_eq!(recovered.terminal_submission_in_flight, 0);
    assert_eq!(
        runtime
            .lifecycle_submission
            .state
            .admission
            .available_permits(),
        CAPACITY
    );
}
