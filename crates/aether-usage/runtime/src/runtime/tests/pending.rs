use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn non_batch_pending_single_writes_are_concurrent_and_globally_bounded() {
    const ITEMS_PER_BATCH: usize =
        super::super::pending::PENDING_PERSISTENCE_SINGLE_WRITE_CONCURRENCY_PER_BATCH * 2;
    const TOTAL_ITEMS: usize =
        ITEMS_PER_BATCH * super::super::pending::PENDING_PERSISTENCE_MAX_BATCH_CONCURRENCY;

    assert_eq!(
        super::super::pending::PENDING_PERSISTENCE_SINGLE_WRITE_CONCURRENCY_PER_BATCH
            * super::super::pending::PENDING_PERSISTENCE_MAX_BATCH_CONCURRENCY,
        super::super::pending::PENDING_PERSISTENCE_SINGLE_WRITE_TARGET_CONCURRENCY
    );

    let store = BlockingNonBatchPendingStore {
        release_writes: Arc::new(tokio::sync::Semaphore::new(0)),
        writes_in_flight: Arc::new(AtomicUsize::new(0)),
        max_writes_in_flight: Arc::new(AtomicUsize::new(0)),
        writes_completed: Arc::new(AtomicUsize::new(0)),
    };
    assert!(!UsageRecordWriter::supports_pending_usage_batch(&store));
    let record_gate = Arc::new(super::super::UsageWorkerRecordConcurrencyGate::new(
        super::super::pending::PENDING_PERSISTENCE_SINGLE_WRITE_TARGET_CONCURRENCY * 2,
    ));
    let completed = Arc::new(AtomicUsize::new(0));
    let degraded = Arc::new(AtomicUsize::new(0));
    let state = Arc::new(super::super::pending::PendingPersistenceState::new(
        TOTAL_ITEMS,
    ));
    let mut tasks = tokio::task::JoinSet::new();

    for batch_index in 0..super::super::pending::PENDING_PERSISTENCE_MAX_BATCH_CONCURRENCY {
        let mut batch = Vec::with_capacity(ITEMS_PER_BATCH);
        for item_index in 0..ITEMS_PER_BATCH {
            let request_id = format!("req-blocking-non-batch-{batch_index}-{item_index}");
            let record = crate::build_upsert_usage_record_from_event(&UsageEvent::new(
                UsageEventType::Pending,
                request_id.clone(),
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    ..UsageEventData::default()
                },
            ))
            .expect("pending record should build");
            state.record_dispatched();
            batch.push(super::super::pending::PendingPersistenceEnvelope {
                item: Box::new(BlockingNonBatchPendingItem {
                    request_id,
                    record,
                    store: store.clone(),
                    record_gate: Arc::clone(&record_gate),
                    completed: Arc::clone(&completed),
                    degraded: Arc::clone(&degraded),
                }),
                _pending_guard: super::super::pending::PendingPersistenceGuard {
                    state: Arc::clone(&state),
                },
            });
        }
        let task_state = Arc::clone(&state);
        tasks.spawn(async move {
            super::super::pending::process_pending_persistence_batch(batch, task_state).await;
        });
    }

    timeout(Duration::from_secs(2), async {
        while store.max_writes_in_flight.load(Ordering::Acquire)
            < super::super::pending::PENDING_PERSISTENCE_SINGLE_WRITE_TARGET_CONCURRENCY
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("non-batch pending writes should fill the bounded concurrency window");
    sleep(Duration::from_millis(25)).await;

    let max_in_flight = store.max_writes_in_flight.load(Ordering::Acquire);
    assert!(max_in_flight > super::super::pending::PENDING_PERSISTENCE_MAX_BATCH_CONCURRENCY);
    assert_eq!(
        max_in_flight,
        super::super::pending::PENDING_PERSISTENCE_SINGLE_WRITE_TARGET_CONCURRENCY
    );
    assert_eq!(
        store.writes_in_flight.load(Ordering::Acquire),
        super::super::pending::PENDING_PERSISTENCE_SINGLE_WRITE_TARGET_CONCURRENCY
    );
    assert_eq!(
        record_gate.max_in_flight(),
        super::super::pending::PENDING_PERSISTENCE_SINGLE_WRITE_TARGET_CONCURRENCY
    );

    store.release_writes.add_permits(TOTAL_ITEMS);
    timeout(Duration::from_secs(2), async {
        while let Some(result) = tasks.join_next().await {
            result.expect("pending batch task should complete");
        }
    })
    .await
    .expect("bounded non-batch pending writes should drain after release");

    assert_eq!(store.writes_completed.load(Ordering::Acquire), TOTAL_ITEMS);
    assert_eq!(completed.load(Ordering::Acquire), TOTAL_ITEMS);
    assert_eq!(degraded.load(Ordering::Acquire), 0);
    assert_eq!(state.pending.load(Ordering::Acquire), 0);
    assert_eq!(store.writes_in_flight.load(Ordering::Acquire), 0);
    assert_eq!(record_gate.in_flight(), 0);
}

#[tokio::test]
async fn saturated_pending_persistence_drops_overflow_and_stays_bounded() {
    const RESIDENT_BOUND: usize = 1_024
        + super::super::pending::PENDING_PERSISTENCE_BATCH_SIZE
            * super::super::pending::PENDING_PERSISTENCE_MAX_BATCH_CONCURRENCY
        + 1;
    const TOTAL_ITEMS: usize = RESIDENT_BOUND + 128;

    let config = UsageRuntimeConfig {
        enabled: true,
        enqueue_retry_buffer_capacity: 1_024,
        ..UsageRuntimeConfig::default()
    };
    let tasks = crate::shutdown::UsageBackgroundTasks::default();
    let dispatcher = super::super::PendingPersistenceDispatcher::spawn(&config, &tasks);
    let store = BlockingNonBatchPendingStore {
        release_writes: Arc::new(tokio::sync::Semaphore::new(0)),
        writes_in_flight: Arc::new(AtomicUsize::new(0)),
        max_writes_in_flight: Arc::new(AtomicUsize::new(0)),
        writes_completed: Arc::new(AtomicUsize::new(0)),
    };
    let record_gate = Arc::new(super::super::UsageWorkerRecordConcurrencyGate::new(
        super::super::pending::PENDING_PERSISTENCE_SINGLE_WRITE_TARGET_CONCURRENCY * 2,
    ));
    let completed = Arc::new(AtomicUsize::new(0));
    let degraded = Arc::new(AtomicUsize::new(0));
    let dispatch_dispatcher = Arc::clone(&dispatcher);
    let dispatch_store = store.clone();
    let dispatch_gate = Arc::clone(&record_gate);
    let dispatch_completed = Arc::clone(&completed);
    let dispatch_degraded = Arc::clone(&degraded);
    let dispatch = tokio::spawn(async move {
        for index in 0..TOTAL_ITEMS {
            let request_id = format!("req-bounded-pending-{index}");
            let record = crate::build_upsert_usage_record_from_event(&UsageEvent::new(
                UsageEventType::Pending,
                request_id.clone(),
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    ..UsageEventData::default()
                },
            ))
            .expect("pending record should build");
            dispatch_dispatcher.dispatch(Box::new(BlockingNonBatchPendingItem {
                request_id,
                record,
                store: dispatch_store.clone(),
                record_gate: Arc::clone(&dispatch_gate),
                completed: Arc::clone(&dispatch_completed),
                degraded: Arc::clone(&dispatch_degraded),
            }));
        }
    });

    timeout(Duration::from_secs(5), dispatch)
        .await
        .expect("overflow dispatch must remain non-blocking")
        .expect("overflow dispatch task should not panic");
    let overflow = dispatcher.state.overflow_total.load(Ordering::Acquire);
    assert!(overflow > 0, "the test must overflow the bounded channel");
    assert_eq!(degraded.load(Ordering::Acquire) as u64, overflow);
    assert!(
        dispatcher.state.max_pending.load(Ordering::Acquire) <= RESIDENT_BOUND,
        "resident pending records exceeded the fixed channel and worker bound"
    );
    store.release_writes.add_permits(TOTAL_ITEMS);
    timeout(Duration::from_secs(5), async {
        while dispatcher.state.pending.load(Ordering::Acquire) != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("all accepted pending records should drain after recovery");
    let writes_completed = store.writes_completed.load(Ordering::Acquire);
    assert_eq!(completed.load(Ordering::Acquire), writes_completed);
    assert_eq!(writes_completed as u64 + overflow, TOTAL_ITEMS as u64);
    assert!(
        store.max_writes_in_flight.load(Ordering::Acquire)
            <= super::super::pending::PENDING_PERSISTENCE_SINGLE_WRITE_TARGET_CONCURRENCY,
        "pending persistence exceeded its fixed worker window"
    );
}

#[tokio::test]
async fn ordered_lifecycle_batches_beyond_submission_worker_count() {
    const REQUESTS: usize = 96;

    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        worker_record_concurrency_limit: Some(1),
        enqueue_retry_workers: 1,
        enqueue_retry_initial_backoff_ms: 1,
        enqueue_retry_max_backoff_ms: 2,
        ..UsageRuntimeConfig::default()
    };
    let store = OrderedBatchUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        pending_batch_sizes: Arc::new(Mutex::new(Vec::new())),
        pending_attempts: Arc::new(Mutex::new(BTreeMap::new())),
        permanent_pending_failure_request_id: None,
        remaining_pending_failures: Arc::new(AtomicUsize::new(0)),
        remaining_pending_panics: Arc::new(AtomicUsize::new(0)),
        remaining_first_byte_panics: Arc::new(AtomicUsize::new(0)),
        queue: Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default())),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let mut request_ids = Vec::with_capacity(REQUESTS);

    for index in 0..REQUESTS {
        let request_id = format!("req-ordered-batch-{index}");
        let seed = build_lifecycle_usage_seed(&terminal_test_plan(&request_id), None);
        runtime.record_pending(&store, seed.clone());
        runtime.record_stream_started(
            &store,
            &seed,
            200,
            Some(&ExecutionTelemetry {
                ttfb_ms: Some(10),
                elapsed_ms: Some(10),
                upstream_bytes: Some(1),
            }),
        );
        request_ids.push(request_id);
    }

    timeout(Duration::from_secs(5), async {
        loop {
            let snapshot = runtime.metrics_snapshot();
            if store.records.lock().expect("records lock").len() == REQUESTS * 2
                && snapshot.lifecycle_submission_pending == 0
                && snapshot.ordered_lifecycle_pending == 0
                && snapshot.pending_persistence_pending == 0
                && snapshot.first_byte_persistence_pending == 0
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("ordered pending and first-byte batches should drain");

    let snapshot = runtime.metrics_snapshot();
    assert!(
        snapshot.pending_persistence_max_batch_size > 7,
        "pending max batch was {}",
        snapshot.pending_persistence_max_batch_size
    );
    assert!(
        snapshot.first_byte_persistence_max_batch_size > 7,
        "first-byte max batch was {}",
        snapshot.first_byte_persistence_max_batch_size
    );
    assert_eq!(
        snapshot.pending_persistence_batch_records_total,
        REQUESTS as u64
    );
    assert_eq!(
        snapshot.first_byte_persistence_batch_records_total,
        REQUESTS as u64
    );

    let records = store.records.lock().expect("records lock");
    for request_id in request_ids {
        let statuses = records
            .iter()
            .filter(|record| record.request_id == request_id)
            .map(|record| record.status.as_str())
            .collect::<Vec<_>>();
        assert_eq!(statuses, vec!["pending", "streaming"]);
    }
}

#[tokio::test]
async fn ordered_lifecycle_retries_pending_and_degrades_first_byte_before_terminal_barrier() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        worker_record_concurrency_limit: Some(1),
        enqueue_retry_initial_backoff_ms: 1,
        enqueue_retry_max_backoff_ms: 2,
        ..UsageRuntimeConfig::default()
    };
    let store = OrderedBatchUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        pending_batch_sizes: Arc::new(Mutex::new(Vec::new())),
        pending_attempts: Arc::new(Mutex::new(BTreeMap::new())),
        permanent_pending_failure_request_id: None,
        remaining_pending_failures: Arc::new(AtomicUsize::new(1)),
        remaining_pending_panics: Arc::new(AtomicUsize::new(1)),
        remaining_first_byte_panics: Arc::new(AtomicUsize::new(1)),
        queue: Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default())),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let request_id = "req-ordered-retry-barrier";
    let seed = build_lifecycle_usage_seed(&terminal_test_plan(request_id), None);

    runtime.record_pending(&store, seed.clone());
    runtime.record_stream_started(
        &store,
        &seed,
        200,
        Some(&ExecutionTelemetry {
            ttfb_ms: Some(9),
            elapsed_ms: Some(9),
            upstream_bytes: Some(1),
        }),
    );
    runtime
        .record_terminal_event_direct(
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

    let records = store.records.lock().expect("records lock");
    let statuses = records
        .iter()
        .filter(|record| record.request_id == request_id)
        .map(|record| record.status.as_str())
        .collect::<Vec<_>>();
    assert_eq!(statuses, vec!["pending", "completed"]);
    drop(records);

    let snapshot = runtime.metrics_snapshot();
    assert!(snapshot.pending_persistence_batch_failed_total >= 2);
    assert!(snapshot.pending_persistence_retried_total >= 2);
    assert_eq!(snapshot.first_byte_persistence_batch_failed_total, 1);
    assert_eq!(snapshot.first_byte_persistence_direct_failed_total, 1);
    assert_eq!(snapshot.first_byte_persistence_fallback_failed_total, 1);
    assert_eq!(snapshot.first_byte_persistence_pending, 0);
    assert_eq!(snapshot.ordered_lifecycle_pending, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn permanent_pending_failure_isolated_without_blocking_healthy_or_terminal_writes() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        worker_record_concurrency_limit: Some(4),
        enqueue_retry_initial_backoff_ms: 1,
        enqueue_retry_max_backoff_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let poison_request_id = "req-permanent-pending-failure";
    let healthy_request_id = "req-after-permanent-pending-failure";
    let pending_attempts = Arc::new(Mutex::new(BTreeMap::new()));
    let pending_batch_sizes = Arc::new(Mutex::new(Vec::new()));
    let store = OrderedBatchUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        pending_batch_sizes: Arc::clone(&pending_batch_sizes),
        pending_attempts: Arc::clone(&pending_attempts),
        permanent_pending_failure_request_id: Some(Arc::from(poison_request_id)),
        remaining_pending_failures: Arc::new(AtomicUsize::new(0)),
        remaining_pending_panics: Arc::new(AtomicUsize::new(0)),
        remaining_first_byte_panics: Arc::new(AtomicUsize::new(0)),
        queue: Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default())),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");

    runtime.record_pending(
        &store,
        build_lifecycle_usage_seed(&terminal_test_plan(poison_request_id), None),
    );
    runtime.record_pending(
        &store,
        build_lifecycle_usage_seed(&terminal_test_plan(healthy_request_id), None),
    );

    let poison_runtime = runtime.clone();
    let poison_store = store.clone();
    let poison_terminal = tokio::spawn(async move {
        poison_runtime
            .record_terminal_event_direct(
                &poison_store,
                UsageEvent::new(
                    UsageEventType::Completed,
                    poison_request_id,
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
    let healthy_runtime = runtime.clone();
    let healthy_store = store.clone();
    let healthy_terminal = tokio::spawn(async move {
        healthy_runtime
            .record_terminal_event_direct(
                &healthy_store,
                UsageEvent::new(
                    UsageEventType::Completed,
                    healthy_request_id,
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

    timeout(Duration::from_secs(2), async {
        poison_terminal
            .await
            .expect("poison terminal task should not panic");
        healthy_terminal
            .await
            .expect("healthy terminal task should not panic");
    })
    .await
    .expect("bounded pending retries must release both terminal barriers");
    timeout(Duration::from_secs(1), async {
        loop {
            let snapshot = runtime.metrics_snapshot();
            if snapshot.lifecycle_submission_pending == 0
                && snapshot.pending_persistence_pending == 0
                && snapshot.ordered_lifecycle_pending == 0
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("pending persistence and ordered lifecycle gauges should drain");

    let records = store.records.lock().expect("records lock");
    let poison_statuses = records
        .iter()
        .filter(|record| record.request_id == poison_request_id)
        .map(|record| record.status.as_str())
        .collect::<Vec<_>>();
    let healthy_statuses = records
        .iter()
        .filter(|record| record.request_id == healthy_request_id)
        .map(|record| record.status.as_str())
        .collect::<Vec<_>>();
    assert_eq!(poison_statuses, vec!["completed"]);
    assert_eq!(healthy_statuses, vec!["pending", "completed"]);
    drop(records);

    let attempts = pending_attempts.lock().expect("pending attempts lock");
    assert_eq!(
        attempts.get(poison_request_id).copied(),
        Some(
            (super::super::pending::PENDING_PERSISTENCE_BATCH_RETRIES_BEFORE_ISOLATION
                + super::super::pending::PENDING_PERSISTENCE_SINGLE_RETRIES_BEFORE_DEGRADE)
                as usize
        )
    );
    assert!(
        (1..=3).contains(
            &attempts
                .get(healthy_request_id)
                .copied()
                .expect("healthy pending record should be attempted")
        ),
        "a healthy record may share the failed batch but must need only one isolated write"
    );
    drop(attempts);
    assert_eq!(
        pending_batch_sizes
            .lock()
            .expect("pending batch sizes lock")
            .len(),
        6,
        "batch isolation plus bounded single retries must have fixed write cost"
    );

    let snapshot = runtime.metrics_snapshot();
    assert_eq!(snapshot.pending_persistence_batch_failed_total, 5);
    assert_eq!(snapshot.pending_persistence_overflow_total, 1);
    assert!((5..=7).contains(&snapshot.pending_persistence_retried_total));
    assert_eq!(snapshot.pending_persistence_pending, 0);
    assert_eq!(snapshot.ordered_lifecycle_pending, 0);
}

#[tokio::test]
async fn permanent_ordered_first_byte_failure_degrades_and_allows_terminal_progress() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        worker_record_concurrency_limit: Some(1),
        enqueue_retry_initial_backoff_ms: 1,
        enqueue_retry_max_backoff_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let request_id = "req-permanent-ordered-first-byte-failure";
    let remaining_first_byte_panics = Arc::new(AtomicUsize::new(usize::MAX));
    let store = OrderedBatchUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        pending_batch_sizes: Arc::new(Mutex::new(Vec::new())),
        pending_attempts: Arc::new(Mutex::new(BTreeMap::new())),
        permanent_pending_failure_request_id: None,
        remaining_pending_failures: Arc::new(AtomicUsize::new(0)),
        remaining_pending_panics: Arc::new(AtomicUsize::new(0)),
        remaining_first_byte_panics: Arc::clone(&remaining_first_byte_panics),
        queue: Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default())),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let seed = build_lifecycle_usage_seed(&terminal_test_plan(request_id), None);

    runtime.record_pending(&store, seed.clone());
    runtime.record_stream_started(
        &store,
        &seed,
        200,
        Some(&ExecutionTelemetry {
            ttfb_ms: Some(9),
            elapsed_ms: Some(12),
            upstream_bytes: Some(1),
        }),
    );
    timeout(
        Duration::from_secs(2),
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
    .expect("terminal should pass the degraded first-byte barrier");
    timeout(Duration::from_secs(1), async {
        loop {
            let snapshot = runtime.metrics_snapshot();
            if snapshot.first_byte_persistence_pending == 0
                && snapshot.ordered_lifecycle_pending == 0
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("first-byte and ordered lifecycle gauges should drain");

    let records = store.records.lock().expect("records lock");
    let statuses = records
        .iter()
        .filter(|record| record.request_id == request_id)
        .map(|record| record.status.as_str())
        .collect::<Vec<_>>();
    assert_eq!(statuses, vec!["pending", "completed"]);
    drop(records);

    assert_eq!(
        remaining_first_byte_panics.load(Ordering::Acquire),
        usize::MAX - 1,
        "an ordered first-byte failure must not spawn an unbounded fallback task"
    );
    let snapshot = runtime.metrics_snapshot();
    assert_eq!(snapshot.first_byte_persistence_batch_failed_total, 1);
    assert_eq!(snapshot.first_byte_persistence_direct_failed_total, 1);
    assert_eq!(snapshot.first_byte_persistence_fallback_failed_total, 1);
    assert_eq!(snapshot.first_byte_persistence_pending, 0);
    assert_eq!(snapshot.ordered_lifecycle_pending, 0);
}
