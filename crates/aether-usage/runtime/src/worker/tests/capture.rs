use super::*;

#[test]
fn usage_event_record_error_classifies_permanent_failures() {
    assert!(usage_event_record_error_is_permanent(
        &DataLayerError::UnexpectedValue("bad payload".to_string())
    ));
    assert!(usage_event_record_error_is_permanent(
        &DataLayerError::Postgres(
            "error returned from database: violates foreign key constraint (SQLSTATE 23503)"
                .to_string()
        )
    ));
    assert!(!usage_event_record_error_is_permanent(
        &DataLayerError::Redis("connection refused".to_string())
    ));
    assert!(!usage_event_record_error_is_permanent(
        &DataLayerError::TimedOut("postgres acquire".to_string())
    ));
}

#[tokio::test]
async fn capture_budget_retry_releases_decoded_lease_and_preserves_pending_payload() {
    let (_runner, worker, recorder) =
        capture_budget_worker(64 * 1024, CaptureRecordOutcome::RetryOnce).await;
    worker
        .queue
        .enqueue(&captured_worker_event())
        .await
        .expect("enqueue");
    let entries = worker
        .queue
        .read_group(&worker.consumer)
        .await
        .expect("read event");
    assert_eq!(entries.len(), 1);
    let retry_entries = entries.clone();
    assert!(matches!(
        worker.process_entries(entries).await,
        Err(DataLayerError::TimedOut(_))
    ));
    assert_eq!(recorder.budget.retained_bytes(), 0);
    let stats = worker.queue.stats().await.expect("pending stats");
    assert_eq!(stats.stream_length, 1);
    assert_eq!(stats.group_pending, 1);
    assert_eq!(
        worker
            .queue
            .dlq_stats()
            .await
            .expect("dlq stats")
            .stream_length,
        0
    );

    // Replay the same pending entry, as reclamation does, without a timing-dependent idle wait.
    worker
        .process_entries(retry_entries)
        .await
        .expect("retry should succeed");
    assert_eq!(recorder.calls.load(Ordering::Acquire), 2);
    assert_eq!(recorder.budget.retained_bytes(), 0);
    let stats = worker.queue.stats().await.expect("ack stats");
    assert_eq!(stats.stream_length, 0);
    assert_eq!(stats.group_pending, 0);
}

#[tokio::test]
async fn capture_budget_downgrade_dead_letter_keeps_exact_original_fields() {
    let (runner, worker, recorder) =
        capture_budget_worker(0, CaptureRecordOutcome::PermanentFailure).await;
    let mut original = captured_worker_event()
        .to_stream_fields()
        .expect("wire serialization");
    original.insert(
        "legacy_marker".to_string(),
        "preserve this field".to_string(),
    );
    runner
        .append_fields_with_maxlen(&worker.config.stream_key, &original, None)
        .await
        .expect("enqueue raw fields");
    let entries = worker
        .queue
        .read_group(&worker.consumer)
        .await
        .expect("read event");
    worker
        .process_entries(entries)
        .await
        .expect("permanent failure should dead letter");
    assert_eq!(recorder.calls.load(Ordering::Acquire), 1);
    assert_eq!(recorder.budget.retained_bytes(), 0);
    assert_eq!(recorder.budget.downgraded_total(), 1);
    let stats = worker.queue.stats().await.expect("ack stats");
    assert_eq!(stats.stream_length, 0);
    assert_eq!(stats.group_pending, 0);
    runner
        .ensure_consumer_group(
            &worker.config.dlq_stream_key,
            "capture-dlq-inspection",
            "0-0",
        )
        .await
        .expect("dlq group");
    let dlq = runner
        .read_group(
            &worker.config.dlq_stream_key,
            "capture-dlq-inspection",
            "capture-inspector",
            1,
            Some(1),
        )
        .await
        .expect("read dlq");
    assert_eq!(dlq.len(), 1);
    let payload: serde_json::Value =
        serde_json::from_str(&dlq[0].fields["payload"]).expect("dlq json");
    assert_eq!(
        payload["fields"],
        serde_json::to_value(original).expect("original fields json")
    );
    assert_eq!(
        payload["error"].as_str(),
        Some("unexpected database value: permanent capture test error")
    );
}

#[tokio::test]
async fn capture_budget_malformed_entry_dead_letters_without_recording() {
    let (runner, worker, recorder) =
        capture_budget_worker(1024, CaptureRecordOutcome::PermanentFailure).await;
    let original = BTreeMap::from([(
        "payload".to_string(),
        "malformed legacy payload".to_string(),
    )]);
    runner
        .append_fields_with_maxlen(&worker.config.stream_key, &original, None)
        .await
        .expect("enqueue raw fields");
    let entries = worker
        .queue
        .read_group(&worker.consumer)
        .await
        .expect("read event");
    worker
        .process_entries(entries)
        .await
        .expect("malformed event should dead letter");
    assert_eq!(recorder.calls.load(Ordering::Acquire), 0);
    assert_eq!(recorder.budget.retained_bytes(), 0);
    assert_eq!(recorder.budget.downgraded_total(), 0);
    let stats = worker.queue.stats().await.expect("ack stats");
    assert_eq!(stats.stream_length, 0);
    assert_eq!(stats.group_pending, 0);
    runner
        .ensure_consumer_group(
            &worker.config.dlq_stream_key,
            "capture-dlq-inspection",
            "0-0",
        )
        .await
        .expect("dlq group");
    let dlq = runner
        .read_group(
            &worker.config.dlq_stream_key,
            "capture-dlq-inspection",
            "capture-inspector",
            1,
            Some(1),
        )
        .await
        .expect("read dlq");
    assert_eq!(dlq.len(), 1);
    let payload: serde_json::Value =
        serde_json::from_str(&dlq[0].fields["payload"]).expect("dlq json");
    assert_eq!(
        payload["fields"],
        serde_json::to_value(original).expect("original fields json")
    );
}

#[tokio::test]
async fn capture_budget_cancelled_record_releases_lease_without_acknowledging() {
    let (_runner, worker, recorder) =
        capture_budget_worker(64 * 1024, CaptureRecordOutcome::Wait).await;
    worker
        .queue
        .enqueue(&captured_worker_event())
        .await
        .expect("enqueue");
    let entries = worker
        .queue
        .read_group(&worker.consumer)
        .await
        .expect("read event");
    let worker = Arc::new(worker);
    let task_worker = Arc::clone(&worker);
    let task = tokio::spawn(async move { task_worker.process_entries(entries).await });
    tokio::time::timeout(Duration::from_secs(1), recorder.entered.notified())
        .await
        .expect("recorder should start");
    assert!(recorder.budget.retained_bytes() > 0);
    task.abort();
    assert!(task
        .await
        .expect_err("task should be cancelled")
        .is_cancelled());
    assert_eq!(recorder.budget.retained_bytes(), 0);
    let stats = worker.queue.stats().await.expect("pending stats");
    assert_eq!(stats.stream_length, 1);
    assert_eq!(stats.group_pending, 1);
}

#[tokio::test]
async fn process_entries_dead_letters_permanent_record_error_and_continues() {
    let runner = Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let queue_runner: Arc<dyn RuntimeQueueStore> = runner.clone();
    let recorder = Arc::new(SelectiveFailingRecorder::default());
    let config = UsageRuntimeConfig {
        enabled: true,
        stream_key: "usage:test:worker:events".to_string(),
        consumer_group: "usage:test:worker:group".to_string(),
        dlq_stream_key: "usage:test:worker:dlq".to_string(),
        consumer_batch_size: 10,
        consumer_block_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let mut worker = UsageQueueWorker::new(queue_runner, recorder.clone(), config, None)
        .expect("worker should build");
    worker.queue =
        worker
            .queue
            .with_dead_letter_encoding_budget(Arc::new(DeadLetterEncodingBudget::new(
                64 * 1024 * 1024,
                4,
            )));
    worker
        .queue
        .ensure_consumer_group()
        .await
        .expect("group should initialize");

    let mut poison = sample_event();
    poison.request_id = "req-worker-poison".to_string();
    let mut ok = sample_event();
    ok.request_id = "req-worker-ok".to_string();
    worker
        .queue
        .enqueue(&poison)
        .await
        .expect("poison event should enqueue");
    worker
        .queue
        .enqueue(&ok)
        .await
        .expect("ok event should enqueue");

    let entries = worker
        .queue
        .read_group(&worker.consumer)
        .await
        .expect("events should read");
    assert_eq!(entries.len(), 2);

    worker
        .process_entries(entries)
        .await
        .expect("permanent failure should not block batch");

    assert_eq!(
        recorder.calls.lock().expect("calls lock").as_slice(),
        ["req-worker-poison", "req-worker-ok"]
    );

    runner
        .ensure_consumer_group(
            "usage:test:worker:dlq",
            "usage:test:worker:dlq-group",
            "0-0",
        )
        .await
        .expect("dlq group should initialize");
    let dlq_entries = runner
        .read_group(
            "usage:test:worker:dlq",
            "usage:test:worker:dlq-group",
            "usage-test-dlq-consumer",
            10,
            Some(1),
        )
        .await
        .expect("dlq should read");
    assert_eq!(dlq_entries.len(), 1);
    let payload = dlq_entries[0]
        .fields
        .get("payload")
        .expect("dlq payload should exist");
    assert!(payload.contains("req-worker-poison"));
    assert!(payload.contains("permanent test error"));
}
