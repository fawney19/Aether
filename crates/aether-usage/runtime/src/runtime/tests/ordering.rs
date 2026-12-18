use super::*;

#[tokio::test]
async fn terminal_seed_preserves_pending_streaming_terminal_order() {
    let config = UsageRuntimeConfig {
        enabled: true,
        worker_record_concurrency_limit: Some(1),
        ..UsageRuntimeConfig::default()
    };
    let queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue,
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let request_id = "req-terminal-seed-ordered";
    let plan = terminal_test_plan(request_id);
    let lifecycle_seed = build_lifecycle_usage_seed(&plan, None);
    let (context_seed, payload_seed) = sync_terminal_test_seeds(request_id);

    runtime.record_pending(&store, lifecycle_seed.clone());
    runtime.record_stream_started(&store, &lifecycle_seed, 200, None);
    runtime
        .record_sync_terminal(&store, context_seed, payload_seed)
        .await;

    timeout(Duration::from_secs(2), async {
        loop {
            let records = store.records.lock().expect("records lock").len();
            if records == 3 && runtime.metrics_snapshot().lifecycle_submission_pending == 0 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("ordered terminal seed should fully persist");

    let records = store.records.lock().expect("records lock");
    assert_eq!(records.len(), 3);
    assert!(records.iter().all(|record| record.request_id == request_id));
    assert_eq!(records[0].status, "pending");
    assert_eq!(records[1].status, "streaming");
    assert_eq!(records[2].status, "completed");
}

#[tokio::test]
async fn awaited_terminal_does_not_hold_permit_behind_queued_terminal_seed() {
    let config = UsageRuntimeConfig {
        enabled: true,
        worker_record_concurrency_limit: Some(1),
        terminal_submission_max_in_flight: 1,
        ..UsageRuntimeConfig::default()
    };
    let queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let store = BlockingWriteQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue,
        write_started: Arc::new(tokio::sync::Notify::new()),
        release_writes: Arc::new(tokio::sync::Notify::new()),
        writes_completed: Arc::new(AtomicUsize::new(0)),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let blocker_started = Arc::new(tokio::sync::Notify::new());
    let release_blocker = Arc::new(tokio::sync::Notify::new());
    let seen = Arc::new(Mutex::new(Vec::new()));

    runtime
        .lifecycle_submission
        .dispatch(Box::new(TestLifecycleSubmissionItem {
            request_id: "req-terminal-seed-deadlock-blocker".to_string(),
            priority: LifecycleSubmissionPriority::Pending,
            started: Some(Arc::clone(&blocker_started)),
            release: Some(Arc::clone(&release_blocker)),
            seen,
        }));
    timeout(Duration::from_secs(1), blocker_started.notified())
        .await
        .expect("lifecycle blocker should start");

    let (context_seed, payload_seed) = sync_terminal_test_seeds("req-terminal-seed-before-awaited");
    runtime
        .record_sync_terminal(&store, context_seed, payload_seed)
        .await;

    let awaited_runtime = runtime.clone();
    let awaited_store = store.clone();
    let awaited_terminal = tokio::spawn(async move {
        awaited_runtime
            .record_terminal_event(
                &awaited_store,
                UsageEvent::new(
                    UsageEventType::Completed,
                    "req-awaited-terminal-after-seed",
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
        while runtime.metrics_snapshot().lifecycle_submission_pending < 3 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("terminal seed and awaited barrier should queue behind the blocker");
    assert_eq!(runtime.metrics_snapshot().terminal_submission_pending, 0);

    let first_write_started = store.write_started.notified();
    release_blocker.notify_one();
    timeout(Duration::from_secs(1), first_write_started)
        .await
        .expect("terminal seed write should start");
    timeout(Duration::from_secs(1), async {
        while runtime.metrics_snapshot().terminal_submission_pending != 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("awaited terminal should queue behind the terminal seed permit");

    let second_write_started = store.write_started.notified();
    store.release_writes.notify_one();
    timeout(Duration::from_secs(1), second_write_started)
        .await
        .expect("awaited terminal write should start after the seed completes");
    store.release_writes.notify_one();
    timeout(Duration::from_secs(2), awaited_terminal)
        .await
        .expect("awaited terminal must not deadlock behind the queued seed")
        .expect("awaited terminal task should not panic");
    timeout(Duration::from_secs(2), async {
        while store.records.lock().expect("records lock").len() != 2
            || runtime.metrics_snapshot().lifecycle_submission_pending != 0
            || store.writes_completed.load(Ordering::Acquire) != 2
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("both terminal records should persist");

    let records = store.records.lock().expect("records lock");
    assert!(records
        .iter()
        .any(|record| record.request_id == "req-terminal-seed-before-awaited"));
    assert!(records
        .iter()
        .any(|record| record.request_id == "req-awaited-terminal-after-seed"));
    assert_eq!(
        runtime.metrics_snapshot().terminal_submission_max_pending,
        2
    );
}

#[tokio::test]
async fn submitted_terminal_does_not_hold_permit_behind_queued_terminal_seed() {
    let config = UsageRuntimeConfig {
        enabled: true,
        worker_record_concurrency_limit: Some(1),
        terminal_submission_max_in_flight: 1,
        ..UsageRuntimeConfig::default()
    };
    let queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let store = BlockingWriteQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue,
        write_started: Arc::new(tokio::sync::Notify::new()),
        release_writes: Arc::new(tokio::sync::Notify::new()),
        writes_completed: Arc::new(AtomicUsize::new(0)),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let blocker_started = Arc::new(tokio::sync::Notify::new());
    let release_blocker = Arc::new(tokio::sync::Notify::new());

    runtime
        .lifecycle_submission
        .dispatch(Box::new(TestLifecycleSubmissionItem {
            request_id: "req-submitted-terminal-deadlock-blocker".to_string(),
            priority: LifecycleSubmissionPriority::Pending,
            started: Some(Arc::clone(&blocker_started)),
            release: Some(Arc::clone(&release_blocker)),
            seen: Arc::new(Mutex::new(Vec::new())),
        }));
    timeout(Duration::from_secs(1), blocker_started.notified())
        .await
        .expect("lifecycle blocker should start");

    let (context_seed, payload_seed) =
        sync_terminal_test_seeds("req-terminal-seed-before-submitted");
    runtime
        .record_sync_terminal(&store, context_seed, payload_seed)
        .await;
    runtime
        .submit_terminal_event(
            &store,
            UsageEvent::new(
                UsageEventType::Completed,
                "req-submitted-terminal-after-seed",
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    status_code: Some(200),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;

    assert_eq!(runtime.metrics_snapshot().terminal_submission_pending, 0);
    assert!(runtime.metrics_snapshot().lifecycle_submission_pending >= 3);

    let first_write_started = store.write_started.notified();
    release_blocker.notify_one();
    timeout(Duration::from_secs(1), first_write_started)
        .await
        .expect("terminal seed write should start");
    timeout(Duration::from_secs(1), async {
        while runtime.metrics_snapshot().terminal_submission_pending != 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("submitted terminal should queue behind the terminal seed permit");

    let second_write_started = store.write_started.notified();
    store.release_writes.notify_one();
    timeout(Duration::from_secs(1), second_write_started)
        .await
        .expect("submitted terminal write should start after the seed completes");
    store.release_writes.notify_one();
    timeout(Duration::from_secs(2), async {
        while store.records.lock().expect("records lock").len() != 2
            || runtime.metrics_snapshot().lifecycle_submission_pending != 0
            || store.writes_completed.load(Ordering::Acquire) != 2
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("queued seed and submitted terminal should both persist");

    let records = store.records.lock().expect("records lock");
    assert!(records
        .iter()
        .any(|record| record.request_id == "req-terminal-seed-before-submitted"));
    assert!(records
        .iter()
        .any(|record| record.request_id == "req-submitted-terminal-after-seed"));
    assert_eq!(
        runtime.metrics_snapshot().terminal_submission_max_pending,
        2
    );
}

#[tokio::test]
async fn terminal_seed_waits_for_its_ordered_turn_before_admission() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        worker_record_concurrency_limit: Some(1),
        terminal_submission_max_in_flight: 1,
        stream_key: "usage:events:test:terminal-seed-turn".to_string(),
        consumer_group: "usage_consumers_test_terminal_seed_turn".to_string(),
        ..UsageRuntimeConfig::default()
    };
    let inner_queue: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let tracked_queue = Arc::new(FlakyAppendQueueStore::new(inner_queue, 0));
    let queue: Arc<dyn RuntimeQueueStore> = tracked_queue.clone();
    let store = BlockingPolicyQueueConfiguredUsageStore::new(queue);
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let request_id = "req-terminal-seed-waits-for-turn";
    let plan = terminal_test_plan(request_id);
    let policy_started = store.policy_started.notified();

    runtime.record_pending(&store, build_lifecycle_usage_seed(&plan, None));
    timeout(Duration::from_secs(1), policy_started)
        .await
        .expect("pending phase should block in body policy");

    let (context_seed, payload_seed) = sync_terminal_test_seeds(request_id);
    runtime
        .record_sync_terminal(&store, context_seed, payload_seed)
        .await;

    let blocked_snapshot = runtime.metrics_snapshot();
    assert_eq!(blocked_snapshot.terminal_submission_pending, 0);
    assert_eq!(blocked_snapshot.terminal_submission_max_pending, 0);
    assert_eq!(blocked_snapshot.terminal_submission_in_flight, 0);
    assert!(blocked_snapshot.lifecycle_submission_pending >= 2);

    store.release_blocked_policy();
    timeout(Duration::from_secs(2), async {
        loop {
            store.release_blocked_policy();
            let snapshot = runtime.metrics_snapshot();
            if tracked_queue.successful_appends.load(Ordering::Acquire) == 1
                && snapshot.lifecycle_submission_pending == 0
                && snapshot.terminal_submission_pending == 0
            {
                break;
            }
            sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("terminal seed should persist after its ordered turn is released");

    let recovered_snapshot = runtime.metrics_snapshot();
    assert_eq!(recovered_snapshot.terminal_submission_max_pending, 1);
    assert_eq!(recovered_snapshot.terminal_submission_max_in_flight, 1);
    assert_eq!(recovered_snapshot.terminal_submission_rejected_total, 0);
    assert_eq!(
        recovered_snapshot.terminal_enqueue_deferred_dropped_total,
        0
    );
}

#[tokio::test]
async fn terminal_seed_backlog_does_not_create_per_request_admission_waiters() {
    const BACKLOG: usize = 16;

    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        worker_record_concurrency_limit: Some(1),
        terminal_submission_max_in_flight: 1,
        stream_key: "usage:events:test:terminal-seed-backlog".to_string(),
        consumer_group: "usage_consumers_test_terminal_seed_backlog".to_string(),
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
                "req-terminal-seed-backlog-blocker",
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    status_code: Some(200),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;
    timeout(Duration::from_secs(1), policy_started)
        .await
        .expect("blocking terminal should hold the only admission permit");

    for index in 0..BACKLOG {
        let request_id = format!("req-terminal-seed-backlog-{index}");
        let (context_seed, payload_seed) = sync_terminal_test_seeds(&request_id);
        runtime
            .record_sync_terminal(&store, context_seed, payload_seed)
            .await;
    }

    timeout(Duration::from_secs(1), async {
        while runtime.metrics_snapshot().terminal_submission_pending < BACKLOG + 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("terminal execution queue should receive the full backlog");
    let blocked_snapshot = runtime.metrics_snapshot();
    assert_eq!(blocked_snapshot.terminal_submission_pending, BACKLOG + 1);
    assert_eq!(
        blocked_snapshot.terminal_submission_max_pending,
        BACKLOG + 1
    );
    assert_eq!(blocked_snapshot.terminal_submission_in_flight, 1);
    assert!(blocked_snapshot.lifecycle_submission_pending <= BACKLOG + 1);

    store.release_blocked_policy();
    timeout(Duration::from_secs(5), async {
        loop {
            store.release_blocked_policy();
            let snapshot = runtime.metrics_snapshot();
            if tracked_queue.successful_appends.load(Ordering::Acquire) == BACKLOG + 1
                && snapshot.lifecycle_submission_pending == 0
                && snapshot.terminal_submission_pending == 0
            {
                break;
            }
            sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("all terminal seeds should recover from admission backpressure");

    let recovered_snapshot = runtime.metrics_snapshot();
    assert_eq!(
        recovered_snapshot.terminal_submission_max_pending,
        BACKLOG + 1
    );
    assert_eq!(recovered_snapshot.terminal_submission_max_in_flight, 1);
    assert_eq!(recovered_snapshot.terminal_submission_rejected_total, 0);
    assert_eq!(recovered_snapshot.terminal_enqueue_failed_total, 0);
    assert_eq!(
        recovered_snapshot.terminal_enqueue_deferred_dropped_total,
        0
    );
}

#[tokio::test]
async fn terminal_permit_wait_does_not_block_unrelated_lifecycle_on_same_shard() {
    let config = UsageRuntimeConfig {
        enabled: true,
        worker_record_concurrency_limit: Some(1),
        terminal_submission_max_in_flight: 1,
        ..UsageRuntimeConfig::default()
    };
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default())),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");

    let held_permit = runtime
        .terminal_submission_state
        .acquire()
        .await
        .expect("test should hold the only terminal permit");
    let blocked_request_id = "req-terminal-permit-hol-blocked";
    let (context_seed, payload_seed) = sync_terminal_test_seeds(blocked_request_id);
    runtime
        .record_sync_terminal(&store, context_seed, payload_seed)
        .await;
    timeout(Duration::from_secs(1), async {
        while runtime.metrics_snapshot().terminal_submission_pending < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("terminal work should reach the dedicated execution queue");

    let unrelated_request_id = "req-terminal-permit-hol-unrelated";
    runtime.record_pending(
        &store,
        build_lifecycle_usage_seed(&terminal_test_plan(unrelated_request_id), None),
    );
    timeout(Duration::from_secs(1), async {
        loop {
            let unrelated_written = {
                let records = store.records.lock().expect("records lock");
                records.iter().any(|record| {
                    record.request_id == unrelated_request_id && record.status == "pending"
                })
            };
            if unrelated_written {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("unrelated lifecycle work must bypass terminal permit wait");
    assert!(!store
        .records
        .lock()
        .expect("records lock")
        .iter()
        .any(|record| record.request_id == blocked_request_id));

    drop(held_permit);
    timeout(Duration::from_secs(2), async {
        loop {
            let snapshot = runtime.metrics_snapshot();
            let terminal_written = store
                .records
                .lock()
                .expect("records lock")
                .iter()
                .any(|record| record.request_id == blocked_request_id);
            if terminal_written
                && snapshot.terminal_submission_pending == 0
                && snapshot.lifecycle_submission_pending == 0
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("terminal work should drain after the permit is released");
}

#[tokio::test]
async fn terminal_build_does_not_block_unrelated_lifecycle_on_same_shard() {
    let config = UsageRuntimeConfig {
        enabled: true,
        worker_record_concurrency_limit: Some(1),
        terminal_submission_max_in_flight: 1,
        ..UsageRuntimeConfig::default()
    };
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default())),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let blocked_request_id = "req-terminal-build-hol-blocked";
    let build_started = Arc::new(tokio::sync::Notify::new());
    let release_build = Arc::new(tokio::sync::Notify::new());
    runtime
        .dispatch_terminal_seed(
            &store,
            blocked_request_id.to_string(),
            LifecycleTerminalUsageSeed::BlockedBuild {
                event: UsageEvent::new(
                    UsageEventType::Completed,
                    blocked_request_id,
                    UsageEventData {
                        provider_name: "openai".to_string(),
                        model: "gpt-5".to_string(),
                        status_code: Some(200),
                        ..UsageEventData::default()
                    },
                ),
                started: Arc::clone(&build_started),
                release: Arc::clone(&release_build),
            },
        )
        .await;
    timeout(Duration::from_secs(1), build_started.notified())
        .await
        .expect("terminal build should start on the dedicated worker");

    let unrelated_request_id = "req-terminal-build-hol-unrelated";
    runtime.record_pending(
        &store,
        build_lifecycle_usage_seed(&terminal_test_plan(unrelated_request_id), None),
    );
    timeout(Duration::from_secs(1), async {
        loop {
            let unrelated_written = {
                let records = store.records.lock().expect("records lock");
                records.iter().any(|record| {
                    record.request_id == unrelated_request_id && record.status == "pending"
                })
            };
            if unrelated_written {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("unrelated lifecycle work must bypass terminal build");
    assert!(!store
        .records
        .lock()
        .expect("records lock")
        .iter()
        .any(|record| record.request_id == blocked_request_id));

    release_build.notify_one();
    timeout(Duration::from_secs(2), async {
        loop {
            let snapshot = runtime.metrics_snapshot();
            let terminal_written = store
                .records
                .lock()
                .expect("records lock")
                .iter()
                .any(|record| record.request_id == blocked_request_id);
            if terminal_written
                && snapshot.terminal_submission_pending == 0
                && snapshot.lifecycle_submission_pending == 0
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("terminal build should drain after release");
}
