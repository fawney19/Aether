use super::*;

#[tokio::test]
async fn usage_worker_defers_reclaim_until_inflight_read_is_processed() {
    let event = sample_event();
    let queue = Arc::new(ReadReclaimRaceProbeQueue::new(RuntimeQueueEntry {
        id: "1-0".to_string(),
        fields: event
            .to_stream_fields()
            .expect("usage event should serialize"),
    }));
    let queue_runner: Arc<dyn RuntimeQueueStore> = queue.clone();
    let config = UsageRuntimeConfig {
        enabled: true,
        stream_key: "usage:test:worker:read-reclaim-race".to_string(),
        consumer_group: "usage:test:worker:read-reclaim-race-group".to_string(),
        dlq_stream_key: "usage:test:worker:read-reclaim-race-dlq".to_string(),
        consumer_batch_size: 1,
        consumer_block_ms: 1_000,
        reclaim_interval_ms: 10,
        reclaim_idle_ms: 1,
        reclaim_count: 1,
        ..UsageRuntimeConfig::default()
    };
    let recorder = Arc::new(SelectiveFailingRecorder::default());
    let worker_recorder: Arc<dyn UsageEventRecorder> = recorder.clone();
    let control = UsageWorkerControl::default();
    let (telemetry_tx, _telemetry_rx) = tokio::sync::mpsc::channel(8);
    let worker = UsageQueueWorker::new(queue_runner, worker_recorder, config, None)
        .expect("worker should build")
        .with_supervisor(control.clone(), telemetry_tx);
    let handle = tokio::spawn(worker.run());

    tokio::time::timeout(Duration::from_secs(1), async {
        while queue.read_calls.load(Ordering::Acquire) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("worker should start the blocking read");

    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        queue.reclaim_calls.load(Ordering::Acquire),
        0,
        "reclaim must not run while XREADGROUP can still return the same PEL entry"
    );
    assert!(recorder.calls.lock().expect("calls lock").is_empty());

    queue.release_read.notify_one();
    tokio::time::timeout(Duration::from_secs(1), async {
        while !queue.acked.load(Ordering::Acquire)
            || queue.reclaim_calls.load(Ordering::Acquire) == 0
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("read entry should be processed before deferred reclaim runs");

    assert_eq!(
        recorder.calls.lock().expect("calls lock").as_slice(),
        [event.request_id.as_str()],
        "the stream entry must be recorded exactly once"
    );
    assert_eq!(queue.read_completed.load(Ordering::Acquire), 1);
    assert!(!queue.first_read_cancelled.load(Ordering::Acquire));

    control.request_shutdown();
    tokio::time::timeout(Duration::from_secs(1), handle)
        .await
        .expect("worker should stop promptly")
        .expect("worker task should not panic");
}

#[tokio::test]
async fn usage_worker_shutdown_cancels_blocking_read_promptly() {
    let event = sample_event();
    let queue = Arc::new(ReadReclaimRaceProbeQueue::new(RuntimeQueueEntry {
        id: "2-0".to_string(),
        fields: event
            .to_stream_fields()
            .expect("usage event should serialize"),
    }));
    let queue_runner: Arc<dyn RuntimeQueueStore> = queue.clone();
    let config = UsageRuntimeConfig {
        enabled: true,
        stream_key: "usage:test:worker:shutdown-read".to_string(),
        consumer_group: "usage:test:worker:shutdown-read-group".to_string(),
        dlq_stream_key: "usage:test:worker:shutdown-read-dlq".to_string(),
        consumer_batch_size: 1,
        consumer_block_ms: 60_000,
        reclaim_interval_ms: 10,
        reclaim_idle_ms: 1,
        reclaim_count: 1,
        ..UsageRuntimeConfig::default()
    };
    let recorder: Arc<dyn UsageEventRecorder> = Arc::new(SelectiveFailingRecorder::default());
    let control = UsageWorkerControl::default();
    let (telemetry_tx, _telemetry_rx) = tokio::sync::mpsc::channel(8);
    let worker = UsageQueueWorker::new(queue_runner, recorder, config, None)
        .expect("worker should build")
        .with_supervisor(control.clone(), telemetry_tx);
    let handle = tokio::spawn(worker.run());

    tokio::time::timeout(Duration::from_secs(1), async {
        while queue.read_calls.load(Ordering::Acquire) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("worker should start the blocking read");

    control.request_shutdown();
    tokio::time::timeout(Duration::from_secs(1), handle)
        .await
        .expect("shutdown should interrupt the blocking read")
        .expect("worker task should not panic");

    assert!(queue.first_read_cancelled.load(Ordering::Acquire));
    assert_eq!(queue.read_completed.load(Ordering::Acquire), 0);
    assert_eq!(queue.reclaim_calls.load(Ordering::Acquire), 0);
}
