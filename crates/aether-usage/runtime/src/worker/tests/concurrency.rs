use super::*;

#[tokio::test]
async fn usage_worker_record_gate_limits_concurrent_record_writes() {
    let runner = Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let queue_runner: Arc<dyn RuntimeQueueStore> = runner.clone();
    let store = Arc::new(SlowUsageStore::default());
    let gate = Arc::new(UsageWorkerRecordConcurrencyGate::new(2));
    let config = UsageRuntimeConfig {
        enabled: true,
        stream_key: "usage:test:worker:record-gate".to_string(),
        consumer_group: "usage:test:worker:record-gate-group".to_string(),
        dlq_stream_key: "usage:test:worker:record-gate-dlq".to_string(),
        consumer_batch_size: 1,
        consumer_block_ms: 1,
        worker_record_concurrency_limit: Some(2),
        ..UsageRuntimeConfig::default()
    };
    let mut handles = Vec::new();
    for worker_index in 0..4 {
        let worker = build_usage_queue_worker_with_record_gate(
            Arc::clone(&queue_runner),
            Arc::clone(&store),
            config.clone(),
            Some(Arc::clone(&gate)),
            Some(worker_index),
        )
        .expect("worker should build");
        worker
            .queue
            .ensure_consumer_group()
            .await
            .expect("group should initialize");
        handles.push(tokio::spawn(async move {
            let entries = worker
                .queue
                .read_group(&worker.consumer)
                .await
                .expect("event should read");
            worker
                .process_entries(entries)
                .await
                .expect("event should process");
        }));
    }

    for index in 0..4 {
        let mut event = sample_event();
        event.request_id = format!("req-record-gate-{index}");
        UsageQueue::new(queue_runner.clone(), config.clone())
            .expect("queue should build")
            .enqueue(&event)
            .await
            .expect("event should enqueue");
    }

    for handle in handles {
        handle.await.expect("worker should complete");
    }

    assert_eq!(
        store.max_active.load(std::sync::atomic::Ordering::Acquire),
        2
    );
    assert_eq!(gate.max_in_flight(), 2);
    assert!(gate.wait_total() > 0);
    assert_eq!(store.records.lock().expect("records lock").len(), 4);
}

#[tokio::test]
async fn usage_worker_reclaim_cursor_advances_on_empty_pages_and_retries_read_errors() {
    let event = sample_event();
    let entry = RuntimeQueueEntry {
        id: "43-0".to_string(),
        fields: event.to_stream_fields().expect("event fields"),
    };
    let runner = Arc::new(ReadReclaimRaceProbeQueue::new(entry.clone()));
    let page = |next_start_id: &str, entries, deleted_ids| RuntimeQueueReclaimPage {
        next_start_id: next_start_id.to_string(),
        entries,
        deleted_ids,
    };
    *runner.reclaim_pages.lock().expect("reclaim pages lock") = Some(VecDeque::from([
        Ok(page("11-0", Vec::new(), vec!["9-0".to_string()])),
        Err(DataLayerError::Redis("temporary reclaim error".to_string())),
        Ok(page("42-0", Vec::new(), Vec::new())),
        Ok(page("0-0", vec![entry], Vec::new())),
        Ok(page("0-0", Vec::new(), Vec::new())),
    ]));
    let recorder = Arc::new(SelectiveFailingRecorder::default());
    let worker = UsageQueueWorker::new(
        runner.clone(),
        recorder.clone(),
        UsageRuntimeConfig::default(),
        None,
    )
    .expect("cursor worker");
    let mut cursor = "0-0".to_string();
    for expected in ["11-0", "11-0", "42-0", "0-0", "0-0"] {
        worker.reclaim_stale_entries(&mut cursor).await;
        assert_eq!(cursor, expected);
    }
    assert_eq!(
        runner
            .reclaim_cursors
            .lock()
            .expect("reclaim cursors lock")
            .as_slice(),
        ["0-0", "11-0", "11-0", "42-0", "0-0"]
    );
    assert_eq!(
        recorder.calls.lock().expect("calls lock").as_slice(),
        [event.request_id]
    );
    assert!(runner.acked.load(Ordering::Acquire));
    assert_eq!(runner.reclaim_calls.load(Ordering::Acquire), 5);
}

#[tokio::test]
async fn usage_worker_reclaim_cursor_advances_after_write_failure_and_revisits_on_wrap() {
    struct FailOnceRecorder(AtomicUsize);

    #[async_trait]
    impl UsageEventRecorder for FailOnceRecorder {
        async fn record_usage_event(&self, _event: &UsageEvent) -> Result<(), DataLayerError> {
            if self.0.fetch_add(1, Ordering::AcqRel) == 0 {
                Err(DataLayerError::TimedOut(
                    "temporary write failure".to_string(),
                ))
            } else {
                Ok(())
            }
        }
    }

    let entry = RuntimeQueueEntry {
        id: "43-0".to_string(),
        fields: sample_event().to_stream_fields().expect("event fields"),
    };
    let runner = Arc::new(ReadReclaimRaceProbeQueue::new(entry.clone()));
    *runner.reclaim_pages.lock().expect("reclaim pages lock") = Some(VecDeque::from([
        Ok(RuntimeQueueReclaimPage {
            next_start_id: "50-0".to_string(),
            entries: vec![entry.clone()],
            deleted_ids: Vec::new(),
        }),
        Ok(RuntimeQueueReclaimPage {
            next_start_id: "0-0".to_string(),
            entries: Vec::new(),
            deleted_ids: Vec::new(),
        }),
        Ok(RuntimeQueueReclaimPage {
            next_start_id: "0-0".to_string(),
            entries: vec![entry],
            deleted_ids: Vec::new(),
        }),
    ]));
    let recorder = Arc::new(FailOnceRecorder(AtomicUsize::new(0)));
    let worker = UsageQueueWorker::new(
        runner.clone(),
        recorder.clone(),
        UsageRuntimeConfig::default(),
        None,
    )
    .expect("cursor worker");
    let mut cursor = "0-0".to_string();
    worker.reclaim_stale_entries(&mut cursor).await;
    assert_eq!(cursor, "50-0");
    assert!(!runner.acked.load(Ordering::Acquire));
    worker.reclaim_stale_entries(&mut cursor).await;
    worker.reclaim_stale_entries(&mut cursor).await;
    assert_eq!(cursor, "0-0");
    assert!(runner.acked.load(Ordering::Acquire));
    assert_eq!(recorder.0.load(Ordering::Acquire), 2);
    assert_eq!(
        runner
            .reclaim_cursors
            .lock()
            .expect("reclaim cursors lock")
            .as_slice(),
        ["0-0", "50-0", "0-0"]
    );
}
