use super::*;

#[test]
fn spawn_workers_uses_configured_worker_count() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        worker_count: 3,
        stream_key: "usage:events:test:worker-count".to_string(),
        consumer_group: "usage_consumers_test_worker_count".to_string(),
        ..UsageRuntimeConfig::default()
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default())),
    };

    let handles = runtime.spawn_workers(Arc::new(store));
    assert_eq!(handles.len(), 3);
    for handle in handles {
        handle.abort();
    }
}

#[test]
fn worker_supervisor_state_records_worker_observations() {
    let state = UsageWorkerSupervisorState::default();

    state.record_observation(UsageWorkerObservation {
        worker_index: Some(1),
        entries_read: 2,
        batch_size: 16,
        reclaimed_entries: 1,
        acked_entries: 2,
        dead_lettered_entries: 1,
        process_failures: 1,
        read_failures: 1,
        reclaim_failures: 1,
    });

    assert_eq!(state.read_batches_total.load(Ordering::Acquire), 1);
    assert_eq!(state.read_entries_total.load(Ordering::Acquire), 2);
    assert_eq!(state.reclaimed_entries_total.load(Ordering::Acquire), 1);
    assert_eq!(state.acked_entries_total.load(Ordering::Acquire), 2);
    assert_eq!(state.dead_lettered_entries_total.load(Ordering::Acquire), 1);
    assert_eq!(state.process_failures_total.load(Ordering::Acquire), 1);
    assert_eq!(state.read_failures_total.load(Ordering::Acquire), 1);
    assert_eq!(state.reclaim_failures_total.load(Ordering::Acquire), 1);
}

#[tokio::test]
async fn worker_supervisor_scales_up_when_reads_stay_full() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        worker_count: 1,
        worker_autoscale_enabled: true,
        worker_max_count: 4,
        worker_scale_interval_ms: 10,
        worker_idle_scale_down_ticks: 100,
        stream_key: "usage:events:test:worker-autoscale-up".to_string(),
        consumer_group: "usage_consumers_test_worker_autoscale_up".to_string(),
        consumer_batch_size: 1,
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
    for index in 0..32 {
        queue
            .enqueue(&UsageEvent::new(
                UsageEventType::Completed,
                format!("req-worker-autoscale-up-{index}"),
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    total_tokens: Some(12),
                    status_code: Some(200),
                    ..UsageEventData::default()
                },
            ))
            .await
            .expect("usage event should enqueue");
    }
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: queue_runner,
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");

    let supervisor = runtime
        .spawn_worker_supervisor(Arc::new(store))
        .expect("supervisor should spawn");
    for _ in 0..100 {
        let snapshot = runtime.metrics_snapshot();
        if snapshot.worker_desired_count > 1 {
            supervisor.abort();
            return;
        }
        sleep(Duration::from_millis(10)).await;
    }
    supervisor.abort();

    let snapshot = runtime.metrics_snapshot();
    assert!(
        snapshot.worker_desired_count > 1,
        "usage worker supervisor should scale up after repeated full reads: {snapshot:?}"
    );
}

#[tokio::test]
async fn worker_supervisor_replaces_worker_after_panic() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        worker_count: 1,
        worker_autoscale_enabled: false,
        worker_max_count: 1,
        worker_scale_interval_ms: 10,
        stream_key: "usage:events:test:worker-panic-recovery".to_string(),
        consumer_group: "usage_consumers_test_worker_panic_recovery".to_string(),
        consumer_batch_size: 1,
        consumer_block_ms: 1,
        reclaim_idle_ms: 60_000,
        reclaim_interval_ms: 60_000,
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
    queue
        .enqueue(&UsageEvent::new(
            UsageEventType::Completed,
            "req-worker-panic-first",
            UsageEventData {
                provider_name: "openai".to_string(),
                model: "gpt-5".to_string(),
                total_tokens: Some(12),
                status_code: Some(200),
                ..UsageEventData::default()
            },
        ))
        .await
        .expect("first usage event should enqueue");

    let records = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::new(PanicOnceQueueConfiguredUsageStore {
        inner: CloneQueueConfiguredUsageStore {
            records: Arc::clone(&records),
            queue: queue_runner,
        },
        remaining_panics: AtomicUsize::new(1),
    });
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let supervisor = runtime
        .spawn_worker_supervisor(Arc::clone(&store))
        .expect("supervisor should spawn");

    for _ in 0..100 {
        if store.remaining_panics.load(Ordering::Acquire) == 0 {
            break;
        }
        sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        store.remaining_panics.load(Ordering::Acquire),
        0,
        "first worker should panic while processing the first event"
    );

    queue
        .enqueue(&UsageEvent::new(
            UsageEventType::Completed,
            "req-worker-panic-second",
            UsageEventData {
                provider_name: "openai".to_string(),
                model: "gpt-5".to_string(),
                total_tokens: Some(24),
                status_code: Some(200),
                ..UsageEventData::default()
            },
        ))
        .await
        .expect("second usage event should enqueue");

    for _ in 0..100 {
        let recorded_second = records
            .lock()
            .expect("records lock")
            .iter()
            .any(|record| record.request_id == "req-worker-panic-second");
        if recorded_second {
            supervisor.abort();
            return;
        }
        sleep(Duration::from_millis(10)).await;
    }
    supervisor.abort();

    let records = records.lock().expect("records lock");
    assert!(
        records
            .iter()
            .any(|record| record.request_id == "req-worker-panic-second"),
        "replacement worker should consume events after the first worker panics: {records:?}"
    );
}
