use super::*;

#[tokio::test]
async fn usage_worker_shared_read_budget_waits_for_slow_recorder_and_releases_on_cancel() {
    let runner = Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let budget = Arc::new(QueueReadBudget::new(4096, 4096));
    let config = receive_budget_worker_config();
    let first_recorder = Arc::new(ControlledRecorder::default());
    let second_recorder = Arc::new(ControlledRecorder::default());
    let first_control = UsageWorkerControl::default();
    let (telemetry, _observations) = tokio::sync::mpsc::channel(16);
    let mut first = UsageQueueWorker::new(
        runner.clone(),
        first_recorder.clone(),
        config.clone(),
        Some(0),
    )
    .expect("first worker")
    .with_supervisor(first_control.clone(), telemetry);
    first.queue = first.queue.with_read_budget(Arc::clone(&budget));
    let queue = first.queue.clone();
    let mut second = UsageQueueWorker::new(runner, second_recorder.clone(), config, Some(1))
        .expect("second worker");
    second.queue = second.queue.with_read_budget(Arc::clone(&budget));
    for index in 0..2 {
        let mut event = sample_event();
        event.request_id = format!("receive-budget-{index}");
        queue.enqueue(&event).await.expect("enqueue");
    }

    let first_handle = tokio::spawn(first.run());
    tokio::time::timeout(Duration::from_secs(1), first_recorder.entered.notified())
        .await
        .expect("first recorder should hold a batch");
    assert!(budget.snapshot().reserved_bytes > 0);
    let second_handle = tokio::spawn(second.run());
    tokio::time::timeout(Duration::from_secs(1), async {
        while budget.snapshot().waiters == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("second worker should wait before reading");
    assert_eq!(second_recorder.calls.load(Ordering::Acquire), 0);
    let stats = queue.stats().await.expect("blocked stats");
    assert_eq!((stats.stream_length, stats.group_pending), (2, 1));

    first_control.request_shutdown();
    first_recorder.release.notify_one();
    tokio::time::timeout(Duration::from_secs(1), first_handle)
        .await
        .expect("first worker should finish its acquired batch")
        .expect("first worker task");
    tokio::time::timeout(Duration::from_secs(1), second_recorder.entered.notified())
        .await
        .expect("second worker should acquire released allowance");
    assert!(budget.snapshot().reserved_bytes > 0);
    second_handle.abort();
    assert!(second_handle
        .await
        .expect_err("cancel worker")
        .is_cancelled());
    assert_eq!(budget.snapshot().reserved_bytes, 0);
    assert_eq!(budget.snapshot().waiters, 0);
    let stats = queue.stats().await.expect("cancelled stats");
    assert_eq!((stats.stream_length, stats.group_pending), (1, 1));
}

#[tokio::test]
async fn usage_worker_read_budget_survives_ack_and_reports_actual_requested_count() {
    let runner = Arc::new(ReadReclaimRaceProbeQueue::new(RuntimeQueueEntry {
        id: "7-0".to_string(),
        fields: sample_event().to_stream_fields().expect("event fields"),
    }));
    runner.block_ack.store(true, Ordering::Release);
    let budget = Arc::new(QueueReadBudget::new(4096, 4096));
    let control = UsageWorkerControl::default();
    let (telemetry, mut observations) = tokio::sync::mpsc::channel(16);
    let mut worker = UsageQueueWorker::new(
        runner.clone(),
        Arc::new(SelectiveFailingRecorder::default()),
        receive_budget_worker_config(),
        Some(3),
    )
    .expect("worker")
    .with_supervisor(control.clone(), telemetry);
    worker.queue = worker.queue.with_read_budget(Arc::clone(&budget));
    runner.release_read.notify_one();
    let handle = tokio::spawn(worker.run());
    tokio::time::timeout(Duration::from_secs(1), runner.ack_entered.notified())
        .await
        .expect("worker should reach ACK");
    assert!(budget.snapshot().reserved_bytes > 0);
    assert!(!runner.acked.load(Ordering::Acquire));
    let observation = observations.recv().await.expect("read observation");
    assert_eq!(observation.worker_index, Some(3));
    assert_eq!(observation.entries_read, 1);
    assert_eq!(observation.batch_size, 1);
    assert_eq!(
        runner
            .requested_counts
            .lock()
            .expect("requested counts lock")
            .as_slice(),
        [1]
    );

    control.request_shutdown();
    runner.release_ack.notify_one();
    tokio::time::timeout(Duration::from_secs(1), handle)
        .await
        .expect("worker should finish ACK before shutdown")
        .expect("worker task");
    assert!(runner.acked.load(Ordering::Acquire));
    assert_eq!(budget.snapshot().reserved_bytes, 0);
}

#[tokio::test]
async fn usage_worker_shutdown_cancels_reclaim_budget_wait_without_reading() {
    use std::future::Future;
    use std::task::Poll;

    let runner = Arc::new(ReadReclaimRaceProbeQueue::new(RuntimeQueueEntry {
        id: "8-0".to_string(),
        fields: sample_event().to_stream_fields().expect("event fields"),
    }));
    let budget = Arc::new(QueueReadBudget::new(4096, 4096));
    let (_, occupied) = budget.reserve(1, 4096).await.expect("occupy budget");
    let control = UsageWorkerControl::default();
    let (telemetry, _observations) = tokio::sync::mpsc::channel(16);
    let mut worker = UsageQueueWorker::new(
        runner.clone(),
        Arc::new(SelectiveFailingRecorder::default()),
        receive_budget_worker_config(),
        None,
    )
    .expect("worker")
    .with_supervisor(control.clone(), telemetry);
    worker.queue = worker.queue.with_read_budget(Arc::clone(&budget));
    let mut cursor = "8-0".to_string();
    let mut reclaim = Box::pin(worker.reclaim_stale_entries(&mut cursor));
    std::future::poll_fn(|cx| {
        assert!(reclaim.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    assert_eq!(budget.snapshot().waiters, 1);
    assert!(runner
        .reclaim_cursors
        .lock()
        .expect("cursors lock")
        .is_empty());
    control.request_shutdown();
    tokio::time::timeout(Duration::from_secs(1), &mut reclaim)
        .await
        .expect("shutdown should cancel budget wait");
    drop(reclaim);
    assert_eq!(cursor, "8-0");
    assert_eq!(budget.snapshot().waiters, 0);
    assert_eq!(budget.snapshot().reserved_bytes, 4096);
    drop(occupied);
    assert_eq!(budget.snapshot().reserved_bytes, 0);
}

#[tokio::test]
async fn usage_worker_shutdown_cancels_inflight_reclaim_and_releases_budget() {
    use std::future::Future;
    use std::task::Poll;

    let runner = Arc::new(ReadReclaimRaceProbeQueue::new(RuntimeQueueEntry {
        id: "9-0".to_string(),
        fields: sample_event().to_stream_fields().expect("event fields"),
    }));
    runner.block_reclaim.store(true, Ordering::Release);
    let budget = Arc::new(QueueReadBudget::new(4096, 4096));
    let control = UsageWorkerControl::default();
    let (telemetry, _observations) = tokio::sync::mpsc::channel(16);
    let mut worker = UsageQueueWorker::new(
        runner.clone(),
        Arc::new(SelectiveFailingRecorder::default()),
        receive_budget_worker_config(),
        None,
    )
    .expect("worker")
    .with_supervisor(control.clone(), telemetry);
    worker.queue = worker.queue.with_read_budget(Arc::clone(&budget));
    let mut cursor = "9-0".to_string();
    let mut reclaim = Box::pin(worker.reclaim_stale_entries(&mut cursor));
    std::future::poll_fn(|cx| {
        assert!(reclaim.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    assert_eq!(budget.snapshot().reserved_bytes, 4096);
    assert_eq!(
        runner
            .reclaim_cursors
            .lock()
            .expect("cursors lock")
            .as_slice(),
        ["9-0"]
    );
    control.request_shutdown();
    tokio::time::timeout(Duration::from_secs(1), &mut reclaim)
        .await
        .expect("shutdown should cancel reclaim I/O");
    drop(reclaim);
    assert_eq!(cursor, "9-0");
    assert!(runner.reclaim_cancelled.load(Ordering::Acquire));
    assert_eq!(budget.snapshot().reserved_bytes, 0);
    assert!(!runner.acked.load(Ordering::Acquire));
}

#[tokio::test]
async fn usage_worker_shutdown_finishes_acquired_reclaim_before_releasing_budget() {
    let runner = Arc::new(ReadReclaimRaceProbeQueue::new(RuntimeQueueEntry {
        id: "10-0".to_string(),
        fields: sample_event().to_stream_fields().expect("event fields"),
    }));
    let budget = Arc::new(QueueReadBudget::new(4096, 4096));
    let recorder = Arc::new(ControlledRecorder::default());
    let control = UsageWorkerControl::default();
    let (telemetry, _observations) = tokio::sync::mpsc::channel(16);
    let mut worker = UsageQueueWorker::new(
        runner.clone(),
        recorder.clone(),
        receive_budget_worker_config(),
        None,
    )
    .expect("worker")
    .with_supervisor(control.clone(), telemetry);
    worker.queue = worker.queue.with_read_budget(Arc::clone(&budget));
    let handle = tokio::spawn(async move {
        let mut cursor = "10-0".to_string();
        worker.reclaim_stale_entries(&mut cursor).await;
        cursor
    });
    tokio::time::timeout(Duration::from_secs(1), recorder.entered.notified())
        .await
        .expect("reclaimed entry should reach recorder");
    control.request_shutdown();
    tokio::task::yield_now().await;
    assert!(!handle.is_finished());
    assert!(budget.snapshot().reserved_bytes > 0);
    assert!(!runner.acked.load(Ordering::Acquire));
    recorder.release.notify_one();
    let cursor = tokio::time::timeout(Duration::from_secs(1), handle)
        .await
        .expect("acquired page should finish processing")
        .expect("reclaim task");
    assert_eq!(cursor, "0-0");
    assert!(runner.acked.load(Ordering::Acquire));
    assert_eq!(budget.snapshot().reserved_bytes, 0);
}

#[tokio::test]
async fn usage_worker_read_budget_processes_oversized_historical_payload() {
    let runner = Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let store = Arc::new(TestUsageStore::default());
    let budget = Arc::new(QueueReadBudget::new(4096, 4096));
    let control = UsageWorkerControl::default();
    let (telemetry, mut observations) = tokio::sync::mpsc::channel(16);
    let mut worker = build_usage_queue_worker_with_record_gate(
        runner.clone(),
        store.clone(),
        receive_budget_worker_config(),
        None,
        None,
    )
    .expect("worker")
    .with_supervisor(control.clone(), telemetry);
    worker.queue = worker.queue.with_read_budget(Arc::clone(&budget));
    worker.capture_memory_budget = Arc::new(EventCaptureMemoryBudget::new(128 * 1024));
    let queue = worker.queue.clone();
    let mut event = sample_event();
    event.data.response_body = Some(serde_json::json!({"legacy": "x".repeat(8192)}));
    let fields = event.to_stream_fields().expect("historical envelope");
    assert!(fields.values().map(String::len).sum::<usize>() > 4096);
    runner
        .append_fields_with_maxlen(&worker.config.stream_key, &fields, None)
        .await
        .expect("append pre-limit message");
    let handle = tokio::spawn(worker.run());
    tokio::time::timeout(Duration::from_secs(1), async {
        while observations
            .recv()
            .await
            .expect("worker observation")
            .acked_entries
            == 0
        {}
    })
    .await
    .expect("oversized message should be recorded and ACKed");
    control.request_shutdown();
    tokio::time::timeout(Duration::from_secs(1), handle)
        .await
        .expect("worker should stop")
        .expect("worker task");
    {
        let records = store.records.lock().expect("records lock");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].response_body, event.data.response_body);
        assert_eq!(records[0].total_tokens, Some(10));
    }
    let snapshot = budget.snapshot();
    assert_eq!(snapshot.reserved_bytes, 0);
    assert_eq!(snapshot.oversized_entries_total, 1);
    assert_eq!(snapshot.oversized_batches_total, 1);
    let stats = queue.stats().await.expect("acked stats");
    assert_eq!((stats.stream_length, stats.group_pending), (0, 0));
    assert_eq!(queue.dlq_stats().await.expect("dlq stats").stream_length, 0);
}
