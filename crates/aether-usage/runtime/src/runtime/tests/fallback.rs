use super::*;

#[tokio::test]
async fn terminal_enqueue_failure_uses_bounded_direct_database_fallback() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        stream_key: "usage:events:test:terminal-circuit".to_string(),
        consumer_group: "usage_consumers_test_terminal_circuit".to_string(),
        consumer_block_ms: 1,
        enqueue_retry_initial_backoff_ms: 1,
        enqueue_retry_max_backoff_ms: 5,
        enqueue_retry_buffer_capacity: 16,
        enqueue_retry_workers: 1,
        ..UsageRuntimeConfig::default()
    };
    let inner_queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let flaky_queue = Arc::new(FlakyAppendQueueStore::new(Arc::clone(&inner_queue), 2));
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: flaky_queue.clone(),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");

    for index in 0..2 {
        runtime
            .record_terminal_event(
                &store,
                UsageEvent::new(
                    UsageEventType::Completed,
                    format!("req-terminal-circuit-{index}"),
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
    }

    let snapshot = runtime.metrics_snapshot();
    assert_eq!(
        snapshot.terminal_enqueue_failed_total, 1,
        "the first terminal submission should attempt Redis before opening the circuit"
    );
    assert_eq!(
        snapshot.terminal_enqueue_deferred_direct_write_total, 2,
        "the failed primary event and circuit-deferred event should use direct fallback"
    );
    assert_eq!(snapshot.terminal_enqueue_deferred_retry_total, 0);
    assert_eq!(snapshot.terminal_enqueue_deferred_dropped_total, 0);
    assert_eq!(snapshot.terminal_direct_fallback_succeeded_total, 2);
    assert_eq!(snapshot.enqueue_retry_scheduled_total, 0);
    assert_eq!(snapshot.enqueue_retry_recovered_total, 0);
    assert_eq!(snapshot.enqueue_retry_pending, 0);
    assert_eq!(snapshot.enqueue_retry_failed_total, 0);
    assert_eq!(snapshot.enqueue_retry_closed_or_unavailable_total, 0);
    assert_eq!(
        store.records.lock().expect("records lock").len(),
        2,
        "both terminal events should be persisted directly"
    );
    assert_eq!(flaky_queue.successful_appends.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn failed_terminal_persistence_does_not_cancel_buffered_first_byte() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        queue_lifecycle_events: true,
        stream_key: "usage:events:test:terminal-total-failure".to_string(),
        consumer_group: "usage_consumers_test_terminal_total_failure".to_string(),
        consumer_block_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let inner_queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(FlakyAppendQueueStore::new(inner_queue, usize::MAX));
    let store = FailingWriteQueueConfiguredUsageStore {
        queue,
        upsert_attempts: Arc::new(AtomicUsize::new(0)),
    };
    let mut runtime = UsageRuntime::new(config).expect("usage runtime should build");
    runtime.enqueue_retry = UsageEnqueueRetryDispatcher::disabled();
    let request_id = "req-terminal-total-failure";
    let generation = runtime
        .lifecycle_coalescer
        .mark_first_byte(request_id)
        .await
        .expect("buffered first-byte generation");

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

    assert!(
        runtime
            .lifecycle_coalescer
            .first_byte_is_current(request_id, generation)
            .await,
        "terminal loss must not discard the only remaining lifecycle transition"
    );
    assert_eq!(
        runtime
            .metrics_snapshot()
            .terminal_enqueue_deferred_dropped_total,
        1
    );

    let direct_request_id = "req-terminal-direct-total-failure";
    let direct_generation = runtime
        .lifecycle_coalescer
        .mark_first_byte(direct_request_id)
        .await
        .expect("direct-path buffered first-byte generation");
    runtime
        .record_terminal_event_direct(
            &store,
            UsageEvent::new(
                UsageEventType::Completed,
                direct_request_id,
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    status_code: Some(200),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;
    assert!(
        runtime
            .lifecycle_coalescer
            .first_byte_is_current(direct_request_id, direct_generation)
            .await,
        "failed direct terminal persistence must not cancel buffered first-byte state"
    );
}

#[tokio::test]
async fn permanent_redis_and_database_failure_keeps_terminal_retry_tasks_bounded() {
    const TOTAL: usize = 32;
    const RETRY_CAPACITY: u64 = 1;
    const RETRY_WORKERS: u64 = 1;

    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        worker_record_concurrency_limit: Some(1),
        terminal_submission_max_in_flight: TOTAL as u64,
        terminal_enqueue_max_in_flight: 1,
        stream_key: "usage:events:test:terminal-permanent-failure".to_string(),
        consumer_group: "usage_consumers_test_terminal_permanent_failure".to_string(),
        consumer_block_ms: 1,
        enqueue_retry_initial_backoff_ms: 1,
        enqueue_retry_max_backoff_ms: 5,
        enqueue_retry_buffer_capacity: RETRY_CAPACITY as usize,
        enqueue_retry_workers: RETRY_WORKERS as usize,
        ..UsageRuntimeConfig::default()
    };
    let inner_queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let flaky_queue = Arc::new(FlakyAppendQueueStore::new(
        Arc::clone(&inner_queue),
        usize::MAX,
    ));
    let queue: Arc<dyn RuntimeQueueStore> = flaky_queue.clone();
    let store = FailingWriteQueueConfiguredUsageStore {
        queue,
        upsert_attempts: Arc::new(AtomicUsize::new(0)),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let mut submissions = tokio::task::JoinSet::new();

    for index in 0..TOTAL {
        let runtime = runtime.clone();
        let store = store.clone();
        submissions.spawn(async move {
            runtime
                .record_terminal_event(
                    &store,
                    UsageEvent::new(
                        UsageEventType::Completed,
                        format!("req-terminal-permanent-failure-{index}"),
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
        });
    }

    let completed_without_waiters = timeout(Duration::from_secs(1), async {
        while let Some(result) = submissions.join_next().await {
            result.expect("terminal submission should not panic");
        }
    })
    .await;
    let saturated_snapshot = runtime.metrics_snapshot();

    flaky_queue.remaining_failures.store(0, Ordering::Release);
    if completed_without_waiters.is_err() {
        submissions.abort_all();
        while submissions.join_next().await.is_some() {}
    }
    wait_for_enqueue_dispatcher_to_drain(
        &runtime,
        saturated_snapshot.enqueue_retry_scheduled_total,
    )
    .await;

    assert!(
        completed_without_waiters.is_ok(),
        "terminal submissions must never wait outside bounded fallback queues"
    );
    assert_eq!(
        saturated_snapshot.terminal_enqueue_deferred_total,
        TOTAL as u64
    );
    assert_eq!(
        saturated_snapshot.terminal_direct_fallback_failed_total,
        TOTAL as u64
    );
    assert_eq!(
        store.upsert_attempts.load(Ordering::Acquire),
        TOTAL,
        "each terminal event should receive one bounded direct write attempt"
    );
    assert_eq!(
        saturated_snapshot.terminal_enqueue_deferred_retry_total
            + saturated_snapshot.terminal_enqueue_deferred_dropped_total,
        TOTAL as u64
    );
    assert_eq!(
        saturated_snapshot.enqueue_retry_scheduled_total,
        saturated_snapshot.terminal_enqueue_deferred_retry_total
    );
    assert!(
        saturated_snapshot.enqueue_retry_pending <= RETRY_CAPACITY + RETRY_WORKERS,
        "retry pending events must stay within active workers plus channel capacity"
    );
    assert!(
        saturated_snapshot.terminal_enqueue_deferred_dropped_total > 0,
        "the test must saturate the bounded retry buffer"
    );
    assert_eq!(
        saturated_snapshot.enqueue_retry_closed_or_unavailable_total,
        saturated_snapshot.terminal_enqueue_deferred_dropped_total
    );
    assert!(saturated_snapshot.terminal_direct_fallback_max_in_flight <= 1);
    assert_eq!(saturated_snapshot.terminal_direct_fallback_in_flight, 0);
    assert_eq!(saturated_snapshot.terminal_enqueue_in_flight, 0);
}

#[tokio::test]
async fn slow_database_fallback_backpressures_excess_at_hard_capacity_and_recovers() {
    const EXCESS_SUBMISSIONS: usize = 16;

    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        worker_record_concurrency_limit: Some(1),
        terminal_submission_max_in_flight: (EXCESS_SUBMISSIONS + 1) as u64,
        terminal_enqueue_max_in_flight: 1,
        stream_key: "usage:events:test:terminal-slow-db-fallback".to_string(),
        consumer_group: "usage_consumers_test_terminal_slow_db_fallback".to_string(),
        consumer_block_ms: 1,
        enqueue_retry_initial_backoff_ms: 1,
        enqueue_retry_max_backoff_ms: 5,
        enqueue_retry_buffer_capacity: 1,
        enqueue_retry_workers: 1,
        ..UsageRuntimeConfig::default()
    };
    let inner_queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let flaky_queue = Arc::new(FlakyAppendQueueStore::new(
        Arc::clone(&inner_queue),
        usize::MAX,
    ));
    let queue: Arc<dyn RuntimeQueueStore> = flaky_queue.clone();
    let store = BlockingWriteQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue,
        write_started: Arc::new(tokio::sync::Notify::new()),
        release_writes: Arc::new(tokio::sync::Notify::new()),
        writes_completed: Arc::new(AtomicUsize::new(0)),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let write_started = store.write_started.notified();
    let first_runtime = runtime.clone();
    let first_store = store.clone();
    let mut first_submission = tokio::spawn(async move {
        first_runtime
            .record_terminal_event(
                &first_store,
                UsageEvent::new(
                    UsageEventType::Completed,
                    "req-terminal-slow-db-fallback-first",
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
    });

    let first_write_started = timeout(Duration::from_secs(1), write_started).await;
    let mut excess = tokio::task::JoinSet::new();
    for index in 0..EXCESS_SUBMISSIONS {
        let runtime = runtime.clone();
        let store = store.clone();
        excess.spawn(async move {
            runtime
                .record_terminal_event(
                    &store,
                    UsageEvent::new(
                        UsageEventType::Completed,
                        format!("req-terminal-slow-db-fallback-excess-{index}"),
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
        });
    }
    let excess_backpressured = timeout(Duration::from_millis(50), async {
        while let Some(result) = excess.join_next().await {
            result.expect("excess terminal submission should not panic");
        }
    })
    .await;
    let saturated_snapshot = runtime.metrics_snapshot();

    flaky_queue.remaining_failures.store(0, Ordering::Release);
    sleep(Duration::from_millis(
        super::super::delay::LIFECYCLE_ENQUEUE_CIRCUIT_OPEN_MS + 25,
    ))
    .await;
    store.release_writes.notify_waiters();
    let first_completed = timeout(Duration::from_secs(1), &mut first_submission).await;
    if first_completed.is_err() {
        first_submission.abort();
        let _ = first_submission.await;
    }
    let excess_recovered = timeout(Duration::from_secs(2), async {
        while let Some(result) = excess.join_next().await {
            result.expect("backpressured terminal submission should not panic");
        }
    })
    .await;
    wait_for_enqueue_dispatcher_to_drain(
        &runtime,
        saturated_snapshot.enqueue_retry_scheduled_total,
    )
    .await;
    let recovered_snapshot = runtime.metrics_snapshot();

    assert!(
        first_write_started.is_ok(),
        "first fallback should reach the writer"
    );
    assert!(
        excess_backpressured.is_err(),
        "excess terminal calls should wait outside the hard resident-work bound"
    );
    assert!(first_completed.is_ok(), "released fallback should complete");
    if excess_recovered.is_err() {
        let snapshot = runtime.metrics_snapshot();
        panic!(
            "backpressured terminal calls should recover after persistence resumes: \
             remaining={} lifecycle_pending={} ordered_pending={} terminal_pending={} \
             terminal_in_flight={} writes_completed={} successful_appends={}",
            excess.len(),
            snapshot.lifecycle_submission_pending,
            snapshot.ordered_lifecycle_pending,
            snapshot.terminal_submission_pending,
            snapshot.terminal_submission_in_flight,
            store.writes_completed.load(Ordering::Acquire),
            flaky_queue.successful_appends.load(Ordering::Acquire),
        );
    }
    assert_eq!(saturated_snapshot.terminal_direct_fallback_limit, 1);
    assert_eq!(saturated_snapshot.terminal_direct_fallback_in_flight, 1);
    assert_eq!(saturated_snapshot.terminal_direct_fallback_max_in_flight, 1);
    assert_eq!(saturated_snapshot.worker_record_concurrency_in_flight, 1);
    assert_eq!(
        saturated_snapshot.worker_record_concurrency_max_in_flight,
        1
    );
    assert_eq!(saturated_snapshot.worker_record_deferred_total, 0);
    assert_eq!(
        saturated_snapshot.terminal_direct_fallback_rejected_total,
        0
    );
    assert_eq!(
        saturated_snapshot.terminal_enqueue_deferred_retry_total
            + saturated_snapshot.terminal_enqueue_deferred_dropped_total,
        0
    );
    assert_eq!(saturated_snapshot.enqueue_retry_pending, 0);
    assert_eq!(store.writes_completed.load(Ordering::Acquire), 1);
    assert_eq!(
        flaky_queue.successful_appends.load(Ordering::Acquire),
        EXCESS_SUBMISSIONS
    );
    assert_eq!(recovered_snapshot.terminal_direct_fallback_in_flight, 0);
    assert_eq!(recovered_snapshot.worker_record_concurrency_in_flight, 0);
    assert_eq!(recovered_snapshot.lifecycle_submission_pending, 0);
    assert_eq!(recovered_snapshot.ordered_lifecycle_pending, 0);
    assert_eq!(
        recovered_snapshot.terminal_direct_fallback_succeeded_total,
        1
    );
}
