use super::*;

#[tokio::test]
async fn stale_lifecycle_generation_keeps_the_current_generation_registered() {
    let coalescer = super::super::LifecycleEventCoalescer::default();
    let request_id = "req-lifecycle-generation";
    let pending_generation = coalescer
        .register(request_id.to_string())
        .await
        .expect("pending generation should register");
    let streaming_generation = coalescer
        .register(request_id.to_string())
        .await
        .expect("streaming generation should register");

    assert!(!coalescer.should_emit(request_id, pending_generation).await);
    assert!(
        coalescer
            .should_emit(request_id, streaming_generation)
            .await
    );
}

#[tokio::test]
async fn lifecycle_submission_panic_releases_admission_and_allows_later_slots() {
    let config = UsageRuntimeConfig {
        enabled: true,
        enqueue_retry_buffer_capacity: 8,
        enqueue_retry_workers: 1,
        worker_record_concurrency_limit: Some(1),
        ..UsageRuntimeConfig::default()
    };
    let tasks = crate::shutdown::UsageBackgroundTasks::default();
    let dispatcher = LifecycleSubmissionDispatcher::spawn(&config, &tasks);
    let request_id = "req-lifecycle-submission-panic";
    dispatcher.dispatch(Box::new(PanickingLifecycleSubmissionItem {
        request_id: request_id.to_string(),
    }));

    timeout(Duration::from_secs(1), async {
        while dispatcher.state.pending.load(Ordering::Acquire) != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the panicked lifecycle slot should release its pending gauge");

    let seen = Arc::new(Mutex::new(Vec::new()));
    dispatcher.dispatch(Box::new(TestLifecycleSubmissionItem {
        request_id: request_id.to_string(),
        priority: LifecycleSubmissionPriority::Terminal,
        started: None,
        release: None,
        seen: Arc::clone(&seen),
    }));
    timeout(Duration::from_secs(1), async {
        while dispatcher.state.processed_total.load(Ordering::Acquire) < 2
            || dispatcher.state.pending.load(Ordering::Acquire) != 0
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("a later slot should run after the panicked slot releases admission");

    assert_eq!(
        seen.lock().expect("lifecycle test seen lock").as_slice(),
        [LifecycleSubmissionPriority::Terminal]
    );
    assert_eq!(dispatcher.state.enqueued_total.load(Ordering::Acquire), 2);
    assert_eq!(dispatcher.state.processed_total.load(Ordering::Acquire), 2);
}

#[tokio::test]
async fn lifecycle_submission_preserves_pending_before_coalesced_first_byte() {
    let config = UsageRuntimeConfig {
        enabled: true,
        enqueue_retry_buffer_capacity: 8,
        enqueue_retry_workers: 1,
        worker_record_concurrency_limit: Some(1),
        ..UsageRuntimeConfig::default()
    };
    let tasks = crate::shutdown::UsageBackgroundTasks::default();
    let dispatcher = LifecycleSubmissionDispatcher::spawn(&config, &tasks);
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let seen = Arc::new(Mutex::new(Vec::new()));

    dispatcher.dispatch(Box::new(TestLifecycleSubmissionItem {
        request_id: "blocker".to_string(),
        priority: LifecycleSubmissionPriority::Pending,
        started: Some(Arc::clone(&started)),
        release: Some(Arc::clone(&release)),
        seen: Arc::clone(&seen),
    }));
    timeout(Duration::from_secs(1), started.notified())
        .await
        .expect("lifecycle worker should start the blocker");

    dispatcher.dispatch(Box::new(TestLifecycleSubmissionItem {
        request_id: "target".to_string(),
        priority: LifecycleSubmissionPriority::Pending,
        started: None,
        release: None,
        seen: Arc::clone(&seen),
    }));
    dispatcher.dispatch(Box::new(TestLifecycleSubmissionItem {
        request_id: "target".to_string(),
        priority: LifecycleSubmissionPriority::Streaming,
        started: None,
        release: None,
        seen: Arc::clone(&seen),
    }));
    dispatcher.dispatch(Box::new(TestLifecycleSubmissionItem {
        request_id: "target".to_string(),
        priority: LifecycleSubmissionPriority::FirstByte,
        started: None,
        release: None,
        seen: Arc::clone(&seen),
    }));

    assert_eq!(dispatcher.state.pending.load(Ordering::Acquire), 2);
    release.notify_one();
    timeout(Duration::from_secs(1), async {
        loop {
            if seen.lock().expect("lifecycle test seen lock").len() == 3 {
                break;
            }
            sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("coalesced lifecycle items should drain");

    let seen = seen.lock().expect("lifecycle test seen lock").clone();
    assert_eq!(
        seen,
        vec![
            LifecycleSubmissionPriority::Pending,
            LifecycleSubmissionPriority::Pending,
            LifecycleSubmissionPriority::FirstByte
        ]
    );
    assert_eq!(dispatcher.state.coalesced_total.load(Ordering::Acquire), 1);
    assert_eq!(dispatcher.state.overflow_total.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn streaming_lifecycle_event_survives_a_superseded_pending_event() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        lifecycle_enqueue_delay_ms: 40,
        stream_key: "usage:events:test:pending-streaming-coalescing".to_string(),
        consumer_group: "usage_consumers_test_pending_streaming_coalescing".to_string(),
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
                "req-pending-streaming-coalescing",
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5.6-sol".to_string(),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;
    sleep(Duration::from_millis(10)).await;
    runtime
        .enqueue_or_write_lifecycle(
            &store,
            UsageEvent::new(
                UsageEventType::Streaming,
                "req-pending-streaming-coalescing",
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5.6-sol".to_string(),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;

    sleep(Duration::from_millis(90)).await;
    let entries = queue
        .read_group("usage-test-consumer-pending-streaming-coalescing")
        .await
        .expect("queue read should succeed");
    assert_eq!(entries.len(), 1);
    let event = UsageEvent::from_stream_fields(&entries[0].fields)
        .expect("queued usage event should parse");
    assert_eq!(event.event_type, UsageEventType::Streaming);
}

#[tokio::test]
async fn pending_lifecycle_enqueue_can_be_delayed() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        lifecycle_enqueue_delay_ms: 30,
        stream_key: "usage:events:test:pending-delay".to_string(),
        consumer_group: "usage_consumers_test_pending_delay".to_string(),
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
        UsageEventType::Pending,
        "req-lifecycle-delay",
        UsageEventData {
            provider_name: "openai".to_string(),
            model: "gpt-5".to_string(),
            ..UsageEventData::default()
        },
    );

    runtime.enqueue_or_write_lifecycle(&store, event).await;

    let immediate = queue
        .read_group("usage-test-consumer-delay")
        .await
        .expect("queue read should succeed");
    assert!(
        immediate.is_empty(),
        "lifecycle event should not enqueue before the delay"
    );

    sleep(Duration::from_millis(60)).await;
    let entries = queue
        .read_group("usage-test-consumer-delay")
        .await
        .expect("queue read should succeed");
    assert_eq!(entries.len(), 1);
    let event = UsageEvent::from_stream_fields(&entries[0].fields)
        .expect("queued usage event should parse");
    assert_eq!(event.request_id, "req-lifecycle-delay");
    assert_eq!(event.event_type, UsageEventType::Pending);
}

#[tokio::test]
async fn lifecycle_delay_worker_respects_each_item_due_time() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        lifecycle_enqueue_delay_ms: 60,
        stream_key: "usage:events:test:per-item-delay".to_string(),
        consumer_group: "usage_consumers_test_per_item_delay".to_string(),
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
                "req-per-item-delay-1",
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;
    sleep(Duration::from_millis(40)).await;
    runtime
        .enqueue_or_write_lifecycle(
            &store,
            UsageEvent::new(
                UsageEventType::Pending,
                "req-per-item-delay-2",
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;

    sleep(Duration::from_millis(50)).await;
    runtime
        .lifecycle_coalescer
        .cancel("req-per-item-delay-2")
        .await;

    let entries = queue
        .read_group("usage-test-consumer-per-item-delay-first")
        .await
        .expect("queue read should succeed");
    assert_eq!(
        entries.len(),
        1,
        "only the first lifecycle event should be due"
    );
    let event = UsageEvent::from_stream_fields(&entries[0].fields)
        .expect("queued usage event should parse");
    assert_eq!(event.request_id, "req-per-item-delay-1");

    let premature_second = queue
        .read_group("usage-test-consumer-per-item-delay-premature-second")
        .await
        .expect("queue read should succeed");
    assert!(
        premature_second.is_empty(),
        "second lifecycle event should not be emitted before its own delay"
    );

    sleep(Duration::from_millis(50)).await;
    let entries = queue
        .read_group("usage-test-consumer-per-item-delay-second")
        .await
        .expect("queue read should succeed");
    assert!(
        entries.is_empty(),
        "second lifecycle event should still be cancellable until its own due time"
    );
}

#[tokio::test]
async fn lifecycle_delay_retains_admission_while_items_reside_in_timer_heap() {
    const CAPACITY: usize = 3;
    const BURST: usize = CAPACITY * 3;

    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: true,
        lifecycle_enqueue_delay_ms: 60_000,
        enqueue_retry_buffer_capacity: CAPACITY,
        ..UsageRuntimeConfig::default()
    };
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default())),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let mut accepted = 0;

    for index in 0..BURST {
        let event = UsageEvent::new(
            UsageEventType::Pending,
            format!("req-delay-heap-bound-{index}"),
            UsageEventData {
                provider_name: "openai".to_string(),
                model: "gpt-5".to_string(),
                ..UsageEventData::default()
            },
        );
        if runtime
            .lifecycle_delay
            .schedule(store.clone(), event, index as u64 + 1)
            .await
            .is_ok()
        {
            accepted += 1;
        }
    }
    assert_eq!(accepted, CAPACITY);

    timeout(Duration::from_secs(1), async {
        while runtime
            .lifecycle_delay
            .sender
            .as_ref()
            .expect("delay sender should be enabled")
            .capacity()
            != CAPACITY
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the delay worker should move accepted items into its timer heap");
    assert_eq!(
        runtime.lifecycle_delay.admission.available_permits(),
        0,
        "moving items out of the channel must not release resident-work admission"
    );

    let overflow = UsageEvent::new(
        UsageEventType::Pending,
        "req-delay-heap-overflow",
        UsageEventData {
            provider_name: "openai".to_string(),
            model: "gpt-5".to_string(),
            ..UsageEventData::default()
        },
    );
    assert!(
        runtime
            .lifecycle_delay
            .schedule(store, overflow, u64::MAX)
            .await
            .is_err(),
        "timer-heap residents must continue to enforce the hard capacity"
    );
}

#[tokio::test]
async fn older_delayed_generation_does_not_discard_latest_lifecycle_event() {
    let coalescer = LifecycleEventCoalescer::default();
    let request_id = "req-latest-lifecycle-generation";
    let older = coalescer.register(request_id.to_string()).await;
    let latest = coalescer.register(request_id.to_string()).await;

    assert!(
        !coalescer
            .should_emit(request_id, older.expect("older generation"))
            .await,
        "the superseded generation must not be emitted"
    );
    assert!(
        coalescer
            .should_emit(request_id, latest.expect("latest generation"))
            .await,
        "checking an older generation must preserve the latest generation"
    );
}

#[tokio::test]
async fn lifecycle_cleanup_tokens_preserve_newer_first_byte_and_terminal_markers() {
    let coalescer = LifecycleEventCoalescer::default();
    let request_id = "req-lifecycle-cleanup-token";
    let delayed_generation = coalescer
        .register(request_id.to_string())
        .await
        .expect("delayed generation");
    let first_byte_generation = coalescer
        .mark_first_byte(request_id)
        .await
        .expect("first-byte generation");

    coalescer.abandon(request_id, delayed_generation).await;
    assert!(
        coalescer.mark_first_byte(request_id).await.is_none(),
        "abandoning an older delayed item must preserve the first-byte marker"
    );

    coalescer.cancel(request_id).await;
    coalescer
        .rollback_first_byte(request_id, first_byte_generation)
        .await;
    assert!(
        coalescer.register(request_id.to_string()).await.is_none(),
        "rolling back an older first-byte enqueue must preserve the terminal marker"
    );

    let retry_request_id = "req-first-byte-marker-retry";
    let retry_generation = coalescer
        .mark_first_byte(retry_request_id)
        .await
        .expect("retry first-byte generation");
    coalescer
        .rollback_first_byte(retry_request_id, retry_generation)
        .await;
    assert!(
        coalescer.mark_first_byte(retry_request_id).await.is_some(),
        "a rejected first-byte enqueue should be allowed to retry"
    );
}
