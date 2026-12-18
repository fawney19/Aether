use super::*;

#[tokio::test]
async fn queued_terminal_usage_does_not_enrich_or_write_before_enqueue() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        stream_key: "usage:events:test:terminal".to_string(),
        consumer_group: "usage_consumers_test_terminal".to_string(),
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
    let store = EnrichmentCountingQueueStore {
        records: Mutex::new(Vec::new()),
        queue: queue_runner,
        enrich_calls: AtomicUsize::new(0),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let event = UsageEvent::new(
        UsageEventType::Completed,
        "req-terminal-queue-1",
        UsageEventData {
            user_id: Some("user-terminal-queue-1".to_string()),
            provider_name: "openai".to_string(),
            model: "gpt-5".to_string(),
            input_tokens: Some(4),
            output_tokens: Some(8),
            total_tokens: Some(12),
            status_code: Some(200),
            ..UsageEventData::default()
        },
    );

    runtime.record_terminal_event(&store, event).await;

    assert_eq!(store.enrich_calls.load(Ordering::Acquire), 0);
    assert!(store.records.lock().expect("records lock").is_empty());
    assert_eq!(
        runtime.metrics_snapshot().enqueue_retry_scheduled_total,
        0,
        "healthy terminal enqueue should be durable before returning"
    );
    let entries = queue
        .read_group("usage-test-terminal-consumer")
        .await
        .expect("queue read should succeed");
    let entry = entries.first().expect("terminal event should be queued");
    let queued =
        UsageEvent::from_stream_fields(&entry.fields).expect("queued terminal event should parse");
    assert_eq!(queued.request_id, "req-terminal-queue-1");
    assert_eq!(queued.event_type, UsageEventType::Completed);
    assert_eq!(queued.data.total_cost_usd, None);
}

fn oversized_full_terminal_event(max_bytes: usize) -> (serde_json::Value, UsageEvent) {
    let body = json!({"content": "full-body".repeat(max_bytes / 16)});
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "oversized-full-capture",
        UsageEventData {
            provider_name: "openai".to_string(),
            model: "gpt-5".to_string(),
            status_code: Some(200),
            total_tokens: Some(12),
            request_body: Some(body.clone()),
            provider_request_body: Some(body.clone()),
            response_body: Some(body.clone()),
            client_response_body: Some(body.clone()),
            ..UsageEventData::default()
        },
    );
    apply_usage_body_capture_policy_to_event(
        UsageBodyCapturePolicy {
            record_level: UsageRequestRecordLevel::Full,
            ..UsageBodyCapturePolicy::default()
        },
        &mut event,
    );
    (body, event)
}

#[tokio::test]
async fn oversized_full_terminal_capture_is_persisted_without_queue_truncation() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        consumer_block_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let queue_runner: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let queue = UsageQueue::new(Arc::clone(&queue_runner), config.clone()).unwrap();
    let store = EnrichmentCountingQueueStore {
        records: Mutex::new(Vec::new()),
        queue: queue_runner,
        enrich_calls: AtomicUsize::new(0),
    };
    let runtime = UsageRuntime::new(config.clone()).unwrap();
    let (body, event) = oversized_full_terminal_event(config.queue_payload_max_bytes);
    assert!(
        event
            .to_bounded_stream_fields(config.queue_payload_max_bytes)
            .unwrap()
            .diagnostics_omitted
    );

    let outcome = runtime.enqueue_or_write_terminal(&store, event).await;

    assert_eq!(
        outcome,
        super::super::TerminalPersistenceOutcome::PersistedDirectly
    );
    assert_eq!(store.enrich_calls.load(Ordering::Acquire), 1);
    assert_eq!(queue.stats().await.unwrap().stream_length, 0);
    let records = store.records.lock().unwrap();
    assert_eq!(records.len(), 1);
    for captured in [
        &records[0].request_body,
        &records[0].provider_request_body,
        &records[0].response_body,
        &records[0].client_response_body,
    ] {
        assert_eq!(captured.as_ref(), Some(&body));
    }
}

#[tokio::test]
async fn oversized_full_terminal_capture_keeps_bounded_queue_fallback() {
    for unavailable in ["writer", "write_failure", "worker_gate", "fallback_gate"] {
        let config = UsageRuntimeConfig {
            enabled: true,
            queue_terminal_events: true,
            consumer_block_ms: 1,
            worker_record_concurrency_limit: Some(1),
            ..UsageRuntimeConfig::default()
        };
        let queue_runner: Arc<dyn RuntimeQueueStore> =
            Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
        let queue = UsageQueue::new(Arc::clone(&queue_runner), config.clone()).unwrap();
        queue.ensure_consumer_group().await.unwrap();
        let store = FailingWriteQueueConfiguredUsageStore {
            queue: Arc::clone(&queue_runner),
            upsert_attempts: Arc::new(AtomicUsize::new(0)),
        };
        let queue_only = QueueOnlyUsageStore {
            queue: queue_runner,
            upsert_attempts: Arc::clone(&store.upsert_attempts),
        };
        let runtime = UsageRuntime::new(config.clone()).unwrap();
        let worker_permit = (unavailable == "worker_gate").then(|| {
            runtime
                .worker_record_gate
                .as_ref()
                .unwrap()
                .try_acquire()
                .unwrap()
        });
        let fallback_permit = (unavailable == "fallback_gate").then(|| {
            runtime
                .terminal_direct_fallback_state
                .try_acquire()
                .unwrap()
        });
        let (_, event) = oversized_full_terminal_event(config.queue_payload_max_bytes);

        let outcome = if unavailable == "writer" {
            runtime.enqueue_or_write_terminal(&queue_only, event).await
        } else {
            runtime.enqueue_or_write_terminal(&store, event).await
        };

        assert_eq!(
            outcome,
            super::super::TerminalPersistenceOutcome::Queued,
            "{unavailable}"
        );
        assert_eq!(
            store.upsert_attempts.load(Ordering::Acquire),
            usize::from(unavailable == "write_failure")
        );
        let entries = queue
            .read_group("oversized-capture-consumer")
            .await
            .unwrap();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].fields["payload"].len() <= config.queue_payload_max_bytes);
        let queued = UsageEvent::from_stream_fields(&entries[0].fields).unwrap();
        assert_eq!(queued.data.total_tokens, Some(12));
        for (body, state) in [
            (&queued.data.request_body, queued.data.request_body_state),
            (
                &queued.data.provider_request_body,
                queued.data.provider_request_body_state,
            ),
            (&queued.data.response_body, queued.data.response_body_state),
            (
                &queued.data.client_response_body,
                queued.data.client_response_body_state,
            ),
        ] {
            assert!(body.is_none());
            assert_eq!(state, Some(UsageBodyCaptureState::Truncated));
        }
        assert_eq!(runtime.metrics_snapshot().terminal_enqueue_failed_total, 0);
        drop((worker_permit, fallback_permit));
    }
}
