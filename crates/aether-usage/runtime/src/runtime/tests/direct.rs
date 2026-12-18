use super::*;

#[derive(Clone, Copy)]
enum DirectTerminalTestEntry {
    PublicDirect,
    OrderedDirect,
    QueueDisabled,
}

async fn invoke_direct_terminal_test_entry(
    entry: DirectTerminalTestEntry,
    runtime: &UsageRuntime,
    store: &NoRedisUsageStore,
    event: UsageEvent,
) -> Option<super::super::TerminalPersistenceOutcome> {
    match entry {
        DirectTerminalTestEntry::PublicDirect => {
            runtime.record_terminal_event_direct(store, event).await;
            None
        }
        DirectTerminalTestEntry::OrderedDirect => Some(
            runtime
                .persist_ordered_terminal_event(store, event, true)
                .await,
        ),
        DirectTerminalTestEntry::QueueDisabled => {
            Some(runtime.enqueue_or_write_terminal(store, event).await)
        }
    }
}

async fn assert_direct_terminal_enrichment_failure_is_not_persisted(
    entry: DirectTerminalTestEntry,
    request_id: &str,
) {
    let runtime = UsageRuntime::new(UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: false,
        ..UsageRuntimeConfig::default()
    })
    .expect("usage runtime");
    let store = NoRedisUsageStore {
        enrichment_failures: AtomicUsize::new(1),
        enriched_costs: Some((0.456, 0.123)),
        ..NoRedisUsageStore::default()
    };
    let generation = runtime
        .lifecycle_coalescer
        .register(request_id.to_string())
        .await
        .expect("delayed lifecycle generation");
    let event = UsageEvent::new(
        UsageEventType::Completed,
        request_id,
        UsageEventData {
            user_id: Some("user-direct-pricing-retry".to_string()),
            provider_name: "openai".to_string(),
            provider_id: Some("provider-direct-pricing-retry".to_string()),
            model: "gpt-5".to_string(),
            input_tokens: Some(4),
            output_tokens: Some(8),
            total_tokens: Some(12),
            total_cost_usd: Some(0.9),
            actual_total_cost_usd: Some(0.8),
            status_code: Some(200),
            ..UsageEventData::default()
        },
    );

    let outcome = timeout(
        Duration::from_secs(2),
        invoke_direct_terminal_test_entry(entry, &runtime, &store, event.clone()),
    )
    .await
    .expect("failed enrichment should release the terminal turn");
    if let Some(outcome) = outcome {
        assert_eq!(outcome, super::super::TerminalPersistenceOutcome::Failed);
    }
    assert_eq!(store.enrichment_calls.load(Ordering::Acquire), 1);
    assert!(store.records.lock().expect("records lock").is_empty());
    {
        let coalescer = &runtime.lifecycle_coalescer;
        let entries = coalescer.shards[coalescer.shard_index(request_id)]
            .entries
            .lock()
            .await;
        let marker = entries
            .get(request_id)
            .expect("delayed marker is preserved");
        assert_eq!(marker.generation, generation);
        assert!(marker.terminal_seen_at.is_none());
    }
    let snapshot = runtime.metrics_snapshot();
    assert_eq!(snapshot.ordered_lifecycle_pending, 0);
    assert_eq!(snapshot.terminal_submission_in_flight, 0);
    assert_eq!(snapshot.enqueue_retry_scheduled_total, 0);

    let outcome = timeout(
        Duration::from_secs(2),
        invoke_direct_terminal_test_entry(entry, &runtime, &store, event),
    )
    .await
    .expect("a later terminal attempt should be able to persist");
    if let Some(outcome) = outcome {
        assert_eq!(
            outcome,
            super::super::TerminalPersistenceOutcome::PersistedDirectly
        );
    }
    assert_eq!(store.enrichment_calls.load(Ordering::Acquire), 2);
    {
        let records = store.records.lock().expect("records lock");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].total_cost_usd, Some(0.456));
        assert_eq!(records[0].actual_total_cost_usd, Some(0.123));
        assert_eq!(records[0].total_tokens, Some(12));
    }
    {
        let coalescer = &runtime.lifecycle_coalescer;
        let entries = coalescer.shards[coalescer.shard_index(request_id)]
            .entries
            .lock()
            .await;
        let marker = entries.get(request_id).expect("successful terminal marker");
        assert!(marker.terminal_seen_at.is_some());
    }
    assert_eq!(runtime.metrics_snapshot().ordered_lifecycle_pending, 0);
    assert_eq!(runtime.metrics_snapshot().terminal_submission_in_flight, 0);
}

#[tokio::test]
async fn direct_terminal_pricing_failure_preserves_lifecycle_and_allows_correct_retry() {
    assert_direct_terminal_enrichment_failure_is_not_persisted(
        DirectTerminalTestEntry::PublicDirect,
        "direct-terminal-pricing-retry",
    )
    .await;
}

#[tokio::test]
async fn ordered_direct_terminal_pricing_failure_returns_failed_before_correct_retry() {
    assert_direct_terminal_enrichment_failure_is_not_persisted(
        DirectTerminalTestEntry::OrderedDirect,
        "ordered-direct-terminal-pricing-retry",
    )
    .await;
}

#[tokio::test]
async fn queue_disabled_terminal_pricing_failure_returns_failed_before_correct_retry() {
    assert_direct_terminal_enrichment_failure_is_not_persisted(
        DirectTerminalTestEntry::QueueDisabled,
        "queue-disabled-terminal-pricing-retry",
    )
    .await;
}

#[tokio::test]
async fn bounded_direct_fallback_pricing_failure_does_not_write_or_report_success() {
    let runtime = UsageRuntime::new(UsageRuntimeConfig {
        enabled: true,
        ..UsageRuntimeConfig::default()
    })
    .expect("usage runtime");
    let store = NoRedisUsageStore {
        enrichment_failures: AtomicUsize::new(1),
        enriched_costs: Some((0.456, 0.123)),
        ..NoRedisUsageStore::default()
    };
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "bounded-fallback-pricing-retry",
        UsageEventData {
            provider_name: "openai".to_string(),
            model: "gpt-5".to_string(),
            total_tokens: Some(12),
            ..UsageEventData::default()
        },
    );
    assert!(
        !runtime
            .try_write_terminal_direct_fallback(&store, &mut event, "test_retry")
            .await
    );
    assert!(store.records.lock().expect("records lock").is_empty());
    let snapshot = runtime.metrics_snapshot();
    assert_eq!(snapshot.terminal_direct_fallback_failed_total, 1);
    assert_eq!(snapshot.terminal_direct_fallback_succeeded_total, 0);
    assert_eq!(snapshot.terminal_direct_fallback_in_flight, 0);

    assert!(
        runtime
            .try_write_terminal_direct_fallback(&store, &mut event, "test_retry")
            .await
    );
    let records = store.records.lock().expect("records lock");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].total_cost_usd, Some(0.456));
    assert_eq!(records[0].actual_total_cost_usd, Some(0.123));
    drop(records);
    assert_eq!(
        runtime
            .metrics_snapshot()
            .terminal_direct_fallback_succeeded_total,
        1
    );
}

#[tokio::test]
async fn terminal_usage_without_redis_writes_directly_to_usage_repository() {
    let runtime = UsageRuntime::new(UsageRuntimeConfig {
        enabled: true,
        ..UsageRuntimeConfig::default()
    })
    .expect("usage runtime should build");
    let store = NoRedisUsageStore::default();
    let event = UsageEvent::new(
        UsageEventType::Completed,
        "req-no-redis-1",
        UsageEventData {
            user_id: Some("user-no-redis-1".to_string()),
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

    let records = store.records.lock().expect("records lock");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].request_id, "req-no-redis-1");
    assert_eq!(records[0].status, "completed");
    assert_eq!(records[0].total_tokens, Some(12));
}

#[tokio::test]
async fn direct_terminal_usage_bypasses_redis_queue_and_writes_repository() {
    let runtime = UsageRuntime::new(UsageRuntimeConfig {
        enabled: true,
        ..UsageRuntimeConfig::default()
    })
    .expect("usage runtime should build");
    let store = QueueConfiguredUsageStore {
        inner: NoRedisUsageStore::default(),
        queue: Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default())),
    };
    let event = UsageEvent::new(
        UsageEventType::Failed,
        "req-direct-terminal-1",
        UsageEventData {
            user_id: Some("user-direct-terminal-1".to_string()),
            provider_name: "openai".to_string(),
            model: "gpt-5".to_string(),
            status_code: Some(503),
            error_message: Some("upstream failed".to_string()),
            ..UsageEventData::default()
        },
    );

    runtime.record_terminal_event_direct(&store, event).await;

    let records = store.inner.records.lock().expect("records lock");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].request_id, "req-direct-terminal-1");
    assert_eq!(records[0].status, "failed");
    assert_eq!(records[0].billing_status, "void");
    assert_eq!(records[0].status_code, Some(503));
}
