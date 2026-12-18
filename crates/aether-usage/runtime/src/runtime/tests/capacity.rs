use super::*;

#[tokio::test]
async fn terminal_submission_pending_decrements_when_waiter_is_cancelled() {
    let state = Arc::new(super::super::TerminalSubmissionState::new(1));
    let first = state
        .acquire()
        .await
        .expect("first terminal submission should acquire");

    let waiter_state = Arc::clone(&state);
    let waiter = tokio::spawn(async move { waiter_state.acquire().await });
    timeout(Duration::from_secs(1), async {
        while state.pending() != 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("cancelled waiter should be counted while it is queued");

    waiter.abort();
    assert!(
        matches!(waiter.await, Err(err) if err.is_cancelled()),
        "admission waiter task should report cancellation"
    );
    assert_eq!(state.pending(), 1);

    drop(first);
    assert_eq!(state.pending(), 0);
    assert_eq!(state.max_pending(), 2);
}

#[tokio::test]
async fn direct_terminal_write_is_visible_to_submission_metrics_until_completion() {
    let config = UsageRuntimeConfig {
        enabled: true,
        worker_record_concurrency_limit: Some(1),
        terminal_submission_max_in_flight: 1,
        ..UsageRuntimeConfig::default()
    };
    let store = BlockingWriteQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default())),
        write_started: Arc::new(tokio::sync::Notify::new()),
        release_writes: Arc::new(tokio::sync::Notify::new()),
        writes_completed: Arc::new(AtomicUsize::new(0)),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let write_started = store.write_started.notified();
    let write_runtime = runtime.clone();
    let write_store = store.clone();
    let write = tokio::spawn(async move {
        write_runtime
            .record_terminal_event_direct(
                &write_store,
                UsageEvent::new(
                    UsageEventType::Completed,
                    "req-direct-terminal-submission-metrics",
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

    timeout(Duration::from_secs(1), write_started)
        .await
        .expect("the direct terminal write should start");
    let in_flight = runtime.metrics_snapshot();
    assert_eq!(in_flight.terminal_submission_pending, 1);
    assert_eq!(in_flight.terminal_submission_in_flight, 1);

    store.release_writes.notify_one();
    timeout(Duration::from_secs(1), write)
        .await
        .expect("the direct terminal write should finish")
        .expect("the direct terminal write task should not panic");
    let completed = runtime.metrics_snapshot();
    assert_eq!(completed.terminal_submission_pending, 0);
    assert_eq!(completed.terminal_submission_in_flight, 0);
    assert_eq!(store.writes_completed.load(Ordering::Acquire), 1);
}

#[tokio::test]
async fn terminal_submission_admission_backpressures_and_recovers_all_events() {
    const EXCESS_SUBMISSIONS: usize = 16;

    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        worker_record_concurrency_limit: Some(1),
        terminal_submission_max_in_flight: 1,
        terminal_enqueue_max_in_flight: 1,
        stream_key: "usage:events:test:terminal-submission-admission".to_string(),
        consumer_group: "usage_consumers_test_terminal_submission_admission".to_string(),
        consumer_block_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let inner_queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let tracked_queue = Arc::new(FlakyAppendQueueStore::new(inner_queue, 0));
    let queue: Arc<dyn RuntimeQueueStore> = tracked_queue.clone();
    let store = BlockingPolicyQueueConfiguredUsageStore::new(queue);
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let policy_started = store.policy_started.notified();
    runtime
        .submit_terminal_event(
            &store,
            UsageEvent::new(
                UsageEventType::Completed,
                "req-terminal-submission-admission-first",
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

    let first_policy_started = timeout(Duration::from_secs(1), policy_started).await;
    let mut pending_submissions = Vec::with_capacity(EXCESS_SUBMISSIONS);
    for index in 0..EXCESS_SUBMISSIONS {
        let runtime = runtime.clone();
        let store = store.clone();
        pending_submissions.push(tokio::spawn(async move {
            runtime
                .submit_terminal_event(
                    &store,
                    UsageEvent::new(
                        UsageEventType::Completed,
                        format!("req-terminal-submission-admission-excess-{index}"),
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
        }));
    }
    for submission in pending_submissions {
        timeout(Duration::from_secs(1), submission)
            .await
            .expect("terminal ownership handoff should not wait for admission")
            .expect("terminal submission handoff task should complete");
    }
    timeout(Duration::from_secs(1), async {
        while runtime.metrics_snapshot().terminal_submission_pending < EXCESS_SUBMISSIONS + 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("terminal submissions should reach the execution backlog");
    let saturated_snapshot = runtime.metrics_snapshot();

    store.release_blocked_policy();
    let all_completed = timeout(Duration::from_secs(2), async {
        loop {
            store.release_blocked_policy();
            if tracked_queue.successful_appends.load(Ordering::Acquire) == EXCESS_SUBMISSIONS + 1
                && runtime.metrics_snapshot().terminal_submission_in_flight == 0
                && runtime.metrics_snapshot().lifecycle_submission_pending == 0
            {
                break;
            }
            sleep(Duration::from_millis(1)).await;
        }
    })
    .await;
    let recovered_snapshot = runtime.metrics_snapshot();

    assert!(
        first_policy_started.is_ok(),
        "first terminal submission should reach policy I/O"
    );
    assert!(all_completed.is_ok(), "all submissions should complete");
    assert_eq!(
        tracked_queue.successful_appends.load(Ordering::Acquire),
        EXCESS_SUBMISSIONS + 1,
        "every admitted terminal event should reach the queue"
    );
    assert_eq!(saturated_snapshot.terminal_submission_limit, 1);
    assert_eq!(
        saturated_snapshot.terminal_submission_pending,
        EXCESS_SUBMISSIONS + 1
    );
    assert_eq!(
        saturated_snapshot.terminal_submission_max_pending,
        EXCESS_SUBMISSIONS + 1
    );
    assert_eq!(saturated_snapshot.terminal_submission_in_flight, 1);
    assert_eq!(saturated_snapshot.terminal_submission_max_in_flight, 1);
    assert_eq!(saturated_snapshot.terminal_submission_rejected_total, 0);
    assert_eq!(store.policy_reads.load(Ordering::Acquire), 1);
    assert_eq!(recovered_snapshot.terminal_submission_in_flight, 0);
}

#[tokio::test]
async fn terminal_enqueue_limit_bounds_primary_burst_and_recovers_all_events() {
    const WORKERS: usize = 4;
    const PRIMARY_LIMIT: usize = 4;
    const BURST: usize = 64;
    const FORCED_FAILURES: usize = 8;

    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        stream_key: "usage:events:test:terminal-dispatch-burst".to_string(),
        consumer_group: "usage_consumers_test_terminal_dispatch_burst".to_string(),
        consumer_block_ms: 1,
        terminal_enqueue_max_in_flight: PRIMARY_LIMIT as u64,
        enqueue_retry_initial_backoff_ms: 1,
        enqueue_retry_max_backoff_ms: 5,
        enqueue_retry_buffer_capacity: BURST,
        enqueue_retry_workers: WORKERS,
        ..UsageRuntimeConfig::default()
    };
    let inner_queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let tracked_queue = Arc::new(
        FlakyAppendQueueStore::new(Arc::clone(&inner_queue), FORCED_FAILURES)
            .with_append_delay_ms(2),
    );
    let queue: Arc<dyn RuntimeQueueStore> = tracked_queue.clone();
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue,
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");

    let mut submissions = Vec::with_capacity(BURST);
    for index in 0..BURST {
        let runtime = runtime.clone();
        let store = store.clone();
        submissions.push(tokio::spawn(async move {
            runtime
                .record_terminal_event(
                    &store,
                    UsageEvent::new(
                        UsageEventType::Completed,
                        format!("req-terminal-dispatch-burst-{index}"),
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
        }));
    }
    for submission in submissions {
        submission
            .await
            .expect("terminal submission should not panic");
    }
    let scheduled = runtime.metrics_snapshot().enqueue_retry_scheduled_total;
    wait_for_enqueue_dispatcher_to_drain(&runtime, scheduled).await;

    let snapshot = runtime.metrics_snapshot();
    assert_eq!(snapshot.enqueue_retry_scheduled_total, scheduled);
    assert_eq!(snapshot.enqueue_retry_recovered_total, scheduled);
    assert_eq!(snapshot.enqueue_retry_pending, 0);
    assert_eq!(snapshot.enqueue_retry_closed_or_unavailable_total, 0);
    assert_eq!(
        tracked_queue.successful_appends.load(Ordering::Acquire)
            + store.records.lock().expect("records lock").len(),
        BURST,
        "every terminal event should reach Redis or bounded direct fallback"
    );
    assert_eq!(
        tracked_queue.append_attempts.load(Ordering::Acquire),
        tracked_queue.successful_appends.load(Ordering::Acquire)
            + snapshot.terminal_enqueue_failed_total as usize
            + snapshot.enqueue_retry_failed_total as usize
    );
    assert!(
        tracked_queue.max_active_appends.load(Ordering::Acquire) <= PRIMARY_LIMIT + WORKERS,
        "Redis queue enqueue concurrency must be bounded by primary and retry limits"
    );
    assert_eq!(snapshot.terminal_enqueue_in_flight, 0);
    assert!(
        snapshot.terminal_enqueue_deferred_direct_write_total
            + snapshot.terminal_enqueue_deferred_retry_total
            > 0,
        "burst submissions above the primary limit should use a bounded fallback"
    );
    assert_eq!(snapshot.terminal_enqueue_deferred_dropped_total, 0);
    assert!(snapshot.terminal_direct_fallback_max_in_flight <= 32);
}

#[tokio::test]
async fn queue_append_failure_prefers_bounded_direct_write_before_retry() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        stream_key: "usage:events:test:retry".to_string(),
        consumer_group: "usage_consumers_test_retry".to_string(),
        consumer_block_ms: 1,
        enqueue_retry_initial_backoff_ms: 1,
        enqueue_retry_max_backoff_ms: 5,
        enqueue_retry_buffer_capacity: 16,
        enqueue_retry_workers: 1,
        ..UsageRuntimeConfig::default()
    };
    let inner_queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let flaky_queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(FlakyAppendQueueStore::new(Arc::clone(&inner_queue), 1));
    let queue = UsageQueue::new(Arc::clone(&inner_queue), config.clone())
        .expect("usage queue should build");
    queue
        .ensure_consumer_group()
        .await
        .expect("consumer group should initialize");
    let store = EnrichmentCountingQueueStore {
        records: Mutex::new(Vec::new()),
        queue: flaky_queue,
        enrich_calls: AtomicUsize::new(0),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let event = UsageEvent::new(
        UsageEventType::Completed,
        "req-terminal-retry-1",
        UsageEventData {
            user_id: Some("user-terminal-retry-1".to_string()),
            provider_name: "openai".to_string(),
            model: "gpt-5".to_string(),
            total_tokens: Some(12),
            status_code: Some(200),
            ..UsageEventData::default()
        },
    );

    runtime.record_terminal_event(&store, event).await;

    assert_eq!(store.enrich_calls.load(Ordering::Acquire), 1);
    assert_eq!(store.records.lock().expect("records lock").len(), 1);
    assert!(
        queue
            .read_group("usage-test-retry-consumer")
            .await
            .expect("queue read should succeed")
            .is_empty(),
        "successful direct fallback should not also schedule Redis retry"
    );
    let snapshot = runtime.metrics_snapshot();
    assert_eq!(snapshot.terminal_direct_fallback_succeeded_total, 1);
    assert_eq!(snapshot.enqueue_retry_scheduled_total, 0);
}
