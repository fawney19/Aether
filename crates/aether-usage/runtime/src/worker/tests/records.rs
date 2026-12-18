use super::*;

#[tokio::test]
async fn write_event_record_persists_usage_and_triggers_settlement() {
    let store = TestUsageStore::default();
    let event = sample_event();

    write_event_record(&store, &event)
        .await
        .expect("worker should write usage record");

    let records = store.records.lock().expect("records lock");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].request_id, "req-worker-123");
    assert_eq!(records[0].status, "completed");
    drop(records);

    let settlements = store.settlements.lock().expect("settlements lock");
    assert_eq!(settlements.len(), 1);
    assert_eq!(settlements[0].request_id, "req-worker-123");
}

#[tokio::test]
async fn same_request_id_terminal_events_reconcile_each_persisted_reservation_token() {
    let store = TestUsageStore::default();
    let mut first = sample_event();
    first.request_id = "shared-client-trace".to_string();
    first.data.actual_total_cost_usd = Some(0.25);
    first.data.request_metadata = Some(serde_json::json!({
        "plan_usage_reservation_token": "server-token-a"
    }));
    let mut second = first.clone();
    second.data.actual_total_cost_usd = Some(0.75);
    second.data.request_metadata = Some(serde_json::json!({
        "plan_usage_reservation_token": "server-token-b"
    }));

    write_event_record(&store, &first)
        .await
        .expect("first terminal event");
    write_event_record(&store, &second)
        .await
        .expect("second terminal event");

    let reconciliations = store.reconciliations.lock().expect("reconciliations lock");
    assert_eq!(reconciliations.len(), 2);
    assert_eq!(reconciliations[0].request_id, "shared-client-trace");
    assert_eq!(reconciliations[0].reservation_token, "server-token-a");
    assert_eq!(reconciliations[0].actual_cost_units, 25_000_000);
    assert_eq!(reconciliations[1].request_id, "shared-client-trace");
    assert_eq!(reconciliations[1].reservation_token, "server-token-b");
    assert_eq!(reconciliations[1].actual_cost_units, 75_000_000);
    assert_eq!(store.records.lock().expect("records lock").len(), 2);
}

#[tokio::test]
async fn replayable_usage_write_does_not_duplicate_transport_owned_proxy_counter() {
    let store = TestUsageStore::default();
    let mut event = sample_event();
    event.data.request_metadata = Some(serde_json::json!({
        "proxy": {"mode": "manual", "node_id": "manual-node-1"}
    }));

    write_event_record(&store, &event)
        .await
        .expect("first usage write should succeed");
    write_event_record(&store, &event)
        .await
        .expect("replayed usage write should succeed");

    assert_eq!(
        store.manual_proxy_counter_calls.load(Ordering::Acquire),
        0,
        "proxy traffic belongs to the transport attempt, not the replayable usage worker"
    );
}

#[tokio::test]
async fn data_event_recorder_enriches_terminal_event_before_write() {
    let store = Arc::new(TestUsageStore::default());
    let recorder = super::super::UsageDataEventRecorder::new(Arc::clone(&store));
    let event = sample_event();

    recorder
        .record_usage_event(&event)
        .await
        .expect("recorder should enrich and write usage");

    assert_eq!(
        store
            .enrich_calls
            .lock()
            .expect("enrich calls lock")
            .as_slice(),
        ["req-worker-123"]
    );
    let records = store.records.lock().expect("records lock");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].total_cost_usd, Some(0.456));
}

#[tokio::test]
async fn data_event_recorder_pricing_timeout_stays_pending_until_successful_reclaim() {
    let runner = Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let store = Arc::new(TestUsageStore::default());
    store
        .enrich_outcomes
        .lock()
        .expect("enrich outcomes lock")
        .extend([
            TestEnrichmentOutcome::TimedOut,
            TestEnrichmentOutcome::Priced {
                listed: 0.456,
                actual: 0.123,
            },
        ]);
    let config = UsageRuntimeConfig {
        consumer_batch_size: 1,
        consumer_block_ms: 1,
        reclaim_count: 1,
        reclaim_idle_ms: 1,
        queue_payload_max_bytes: 4096,
        ..UsageRuntimeConfig::default()
    };
    let budget = Arc::new(QueueReadBudget::new(4096, 4096));
    let mut worker =
        build_usage_queue_worker_with_record_gate(runner, store.clone(), config, None, None)
            .expect("worker should build");
    worker.queue = worker.queue.with_read_budget(Arc::clone(&budget));
    worker.queue.ensure_consumer_group().await.expect("group");
    let mut event = sample_event();
    event.data.request_metadata = Some(serde_json::json!({
        "plan_usage_reservation_token": "pricing-retry-reservation",
        "billing_multiplier_snapshot": {
            "version": 1,
            "factors": {"routing_group": 3.0, "promotion": 0.5},
            "multiplier": 1.5
        }
    }));
    worker.queue.enqueue(&event).await.expect("enqueue");
    let batch = worker
        .queue
        .read_group_reserved(&worker.consumer)
        .await
        .expect("read");
    let error = worker
        .process_entries(batch.entries)
        .await
        .expect_err("pricing timeout must reach the worker");
    drop(batch.reservation);
    assert!(matches!(error, DataLayerError::TimedOut(_)));
    assert!(store.records.lock().expect("records lock").is_empty());
    assert!(store
        .reconciliations
        .lock()
        .expect("reconciliations lock")
        .is_empty());
    assert!(store
        .settlements
        .lock()
        .expect("settlements lock")
        .is_empty());
    let stats = worker.queue.stats().await.expect("pending stats");
    assert_eq!((stats.stream_length, stats.group_pending), (1, 1));
    assert_eq!(
        worker
            .queue
            .dlq_stats()
            .await
            .expect("dlq stats")
            .stream_length,
        0
    );
    assert_eq!(budget.snapshot().reserved_bytes, 0);

    let mut cursor = "0-0".to_string();
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            tokio::time::sleep(Duration::from_millis(1)).await;
            worker.reclaim_stale_entries(&mut cursor).await;
            if !store.records.lock().expect("records lock").is_empty() {
                break;
            }
        }
    })
    .await
    .expect("pending entry should become reclaimable");

    {
        let records = store.records.lock().expect("records lock");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].total_cost_usd, Some(0.456));
        assert_eq!(records[0].actual_total_cost_usd, Some(0.123));
        assert_eq!(records[0].total_tokens, Some(10));
        assert_eq!(
            records[0].request_metadata.as_ref().unwrap()["billing_multiplier_snapshot"]
                ["multiplier"],
            1.5
        );
    }
    {
        let reconciliations = store.reconciliations.lock().expect("reconciliations lock");
        assert_eq!(reconciliations.len(), 1);
        assert_eq!(reconciliations[0].actual_cost_units, 68_400_000);
        assert_eq!(
            reconciliations[0].reservation_token,
            "pricing-retry-reservation"
        );
    }
    {
        let settlements = store.settlements.lock().expect("settlements lock");
        assert_eq!(settlements.len(), 1);
        assert_eq!(settlements[0].billing_cost_usd, Some(0.456 * 1.5));
        assert_eq!(settlements[0].actual_total_cost_usd, 0.123);
    }
    assert_eq!(
        store.enrich_calls.lock().expect("enrich calls lock").len(),
        2
    );
    let stats = worker.queue.stats().await.expect("acked stats");
    assert_eq!((stats.stream_length, stats.group_pending), (0, 0));
    assert_eq!(
        worker
            .queue
            .dlq_stats()
            .await
            .expect("dlq stats")
            .stream_length,
        0
    );
    assert_eq!(budget.snapshot().reserved_bytes, 0);
}

#[tokio::test]
async fn data_event_recorder_successful_unpriced_enrichment_keeps_existing_write_behavior() {
    let store = Arc::new(TestUsageStore::default());
    store
        .enrich_outcomes
        .lock()
        .expect("enrich outcomes lock")
        .push_back(TestEnrichmentOutcome::Unpriced);
    let recorder = super::super::UsageDataEventRecorder::new(Arc::clone(&store));
    recorder
        .record_usage_event(&sample_event())
        .await
        .expect("missing pricing is a successful enrichment outcome");
    let records = store.records.lock().expect("records lock");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].total_cost_usd, None);
    assert_eq!(records[0].actual_total_cost_usd, None);
}

#[tokio::test]
async fn data_event_recorder_skips_enrichment_for_lifecycle_event() {
    let store = Arc::new(TestUsageStore::default());
    let recorder = super::super::UsageDataEventRecorder::new(Arc::clone(&store));
    let mut event = sample_event();
    event.event_type = UsageEventType::Pending;

    recorder
        .record_usage_event(&event)
        .await
        .expect("recorder should write lifecycle usage");

    assert!(store
        .enrich_calls
        .lock()
        .expect("enrich calls lock")
        .is_empty());
    let records = store.records.lock().expect("records lock");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].total_cost_usd, None);
}

#[tokio::test]
async fn data_event_recorder_serializes_same_request_id_writes() {
    let store = Arc::new(SlowUsageStore::default());
    let recorder = Arc::new(super::super::UsageDataEventRecorder::new(Arc::clone(
        &store,
    )));
    let mut first = sample_event();
    first.request_id = "req-same".to_string();
    first.event_type = UsageEventType::Pending;
    let mut second = sample_event();
    second.request_id = "req-same".to_string();
    second.event_type = UsageEventType::Completed;

    let first_recorder = Arc::clone(&recorder);
    let second_recorder = Arc::clone(&recorder);
    tokio::try_join!(
        async move { first_recorder.record_usage_event(&first).await },
        async move { second_recorder.record_usage_event(&second).await }
    )
    .expect("same request writes should both succeed");

    assert_eq!(
        store.max_active.load(std::sync::atomic::Ordering::Acquire),
        1
    );
    assert_eq!(store.records.lock().expect("records lock").len(), 2);
}

#[tokio::test]
async fn data_event_recorder_defers_when_database_pool_is_under_pressure() {
    let store = Arc::new(SlowUsageStore::default());
    store.db_pressure.store(true, Ordering::Release);
    let gate = Arc::new(UsageWorkerRecordConcurrencyGate::new(1));
    let recorder =
        super::super::UsageDataEventRecorder::with_record_gate_and_database_pressure_defer(
            Arc::clone(&store),
            Some(Arc::clone(&gate)),
        );

    recorder
        .record_usage_event(&sample_event())
        .await
        .expect("recorder should write after brief defer");

    assert_eq!(gate.deferred_total(), 1);
    assert_eq!(store.records.lock().expect("records lock").len(), 1);
}
