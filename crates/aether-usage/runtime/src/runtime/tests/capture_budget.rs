use super::*;

fn event_capture_budget_retry_event(
    budget: &Arc<crate::event_capture_budget::EventCaptureMemoryBudget>,
) -> UsageEvent {
    let mut event = UsageEvent {
        event_type: UsageEventType::Failed,
        request_id: "event-capture-budget-retry".to_string(),
        timestamp_ms: 123_000,
        data: UsageEventData {
            provider_name: "provider".to_string(),
            model: "model".to_string(),
            input_tokens: Some(100),
            output_tokens: Some(500),
            total_tokens: Some(600),
            cache_read_input_tokens: Some(0),
            status_code: Some(502),
            error_category: Some("upstream_error".to_string()),
            error_message: Some("upstream failed".to_string()),
            response_body: Some(json!({"diagnostic": "x".repeat(1000)})),
            response_body_state: Some(UsageBodyCaptureState::Inline),
            request_metadata: Some(json!({
                "plan_usage_reservation_token": "550e8400-e29b-41d4-a716-446655440000",
                "provider_service_tier": "priority",
                "provider_cache_ttl_minutes": 60
            })),
            ..UsageEventData::default()
        },
    };
    event.data.apply_capture_memory_budget(Arc::clone(budget));
    event
}

#[tokio::test]
async fn event_capture_budget_bounds_blocked_policy_waiters_and_releases_on_cancel_or_basic() {
    for limit in [0, 64 * 1024] {
        let runtime = UsageRuntime::new(UsageRuntimeConfig::default()).expect("runtime");
        let store = BlockingPolicyQueueConfiguredUsageStore::new(Arc::new(RuntimeState::memory(
            MemoryRuntimeStateConfig::default(),
        )));
        let budget = Arc::new(crate::event_capture_budget::EventCaptureMemoryBudget::new(
            limit,
        ));
        let start = || {
            let runtime = runtime.clone();
            let store = store.clone();
            let budget = Arc::clone(&budget);
            tokio::spawn(async move {
                let mut event = UsageEvent::new(
                    UsageEventType::Completed,
                    "event-capture-budget-policy",
                    UsageEventData {
                        input_tokens: Some(100),
                        output_tokens: Some(500),
                        response_body: Some(json!("x".repeat(40 * 1024))),
                        ..UsageEventData::default()
                    },
                );
                runtime
                    .apply_body_capture_policy_with_budget(&store, &mut event, budget)
                    .await;
                event
            })
        };
        let reading = start();
        timeout(Duration::from_secs(2), store.policy_started.notified())
            .await
            .expect("policy read is blocked");
        let retained = budget.retained_bytes();
        assert_eq!(retained == 0, limit == 0);
        assert!(retained <= limit);
        let previous_denials = budget.downgraded_total();
        let waiting = start();
        timeout(Duration::from_secs(2), async {
            while budget.downgraded_total() == previous_denials {
                sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("waiting event must apply budget before acquiring policy mutex");
        assert_eq!(store.policy_reads.load(Ordering::Acquire), 1);
        assert_eq!(budget.retained_bytes(), retained);
        waiting.abort();
        assert!(waiting
            .await
            .expect_err("waiting task aborted")
            .is_cancelled());
        assert_eq!(budget.retained_bytes(), retained);
        reading.abort();
        assert!(reading
            .await
            .expect_err("reading task aborted")
            .is_cancelled());
        assert_eq!(budget.retained_bytes(), 0);

        let completing = start();
        timeout(Duration::from_secs(2), store.policy_started.notified())
            .await
            .expect("replacement policy read starts");
        assert_eq!(budget.retained_bytes(), retained);
        store.release_blocked_policy();
        let event = timeout(Duration::from_secs(2), completing)
            .await
            .expect("Basic policy completes")
            .expect("policy task completion");
        assert!(event.data.response_body.is_none());
        assert_eq!(
            event.data.response_body_state,
            Some(UsageBodyCaptureState::Disabled)
        );
        assert_eq!(event.data.input_tokens, Some(100));
        assert_eq!(event.data.output_tokens, Some(500));
        assert_eq!(
            budget.retained_bytes(),
            0,
            "Basic returns the lease while the event is still alive"
        );
    }
}

#[tokio::test]
async fn event_capture_budget_retry_holds_lease_and_preserves_event_after_recovery() {
    for limit in [0, 64 * 1024] {
        let config = UsageRuntimeConfig {
            enabled: true,
            queue_terminal_events: true,
            consumer_block_ms: 1,
            enqueue_retry_initial_backoff_ms: 1,
            enqueue_retry_max_backoff_ms: 2,
            ..UsageRuntimeConfig::default()
        };
        let inner: Arc<dyn RuntimeQueueStore> =
            Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
        let flaky = Arc::new(FlakyAppendQueueStore::new(inner, usize::MAX));
        let queue = UsageQueue::new(flaky.clone(), config.clone()).expect("retry queue");
        queue.ensure_consumer_group().await.expect("consumer group");
        let budget = Arc::new(crate::event_capture_budget::EventCaptureMemoryBudget::new(
            limit,
        ));
        let event = event_capture_budget_retry_event(&budget);
        let expected_fields = event.to_stream_fields().expect("expected wire event");
        let retained = budget.retained_bytes();
        assert_eq!(retained == 0, limit == 0);
        let (sender, receiver) = mpsc::channel(1);
        let metrics = Arc::new(super::super::retry::UsageEnqueueDispatcherMetrics::default());
        let dispatcher = UsageEnqueueRetryDispatcher {
            senders: vec![sender],
            metrics: Arc::clone(&metrics),
        };
        assert!(dispatcher.schedule(
            queue.clone(),
            event,
            "terminal",
            DataLayerError::Redis("initial failure".to_string())
        ));
        let worker = tokio::spawn(super::super::retry::run_usage_enqueue_retry_worker(
            0,
            config,
            receiver,
            Arc::clone(&metrics),
        ));
        timeout(Duration::from_secs(2), async {
            while metrics.retry_failed_total.load(Ordering::Acquire) < 2 {
                sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("two retry failures");
        assert_eq!(budget.retained_bytes(), retained);
        assert_eq!(dispatcher.pending(), 1);
        flaky.remaining_failures.store(0, Ordering::Release);
        drop(dispatcher);
        timeout(Duration::from_secs(2), worker)
            .await
            .expect("retry recovery")
            .expect("worker completion");
        assert_eq!(budget.retained_bytes(), 0);
        assert_eq!(metrics.pending.load(Ordering::Acquire), 0);
        let entries = queue
            .read_group("capture-budget-consumer")
            .await
            .expect("persisted queue");
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].fields, expected_fields,
            "retry must preserve identity, terminal failure, billing, and truncation metadata"
        );
    }
}

#[tokio::test]
async fn event_capture_budget_retry_cancellation_releases_owned_body() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_terminal_events: true,
        enqueue_retry_initial_backoff_ms: 1,
        enqueue_retry_max_backoff_ms: 2,
        ..UsageRuntimeConfig::default()
    };
    let inner: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let flaky = Arc::new(FlakyAppendQueueStore::new(inner, usize::MAX));
    let queue = UsageQueue::new(flaky, config.clone()).expect("retry queue");
    let budget = Arc::new(crate::event_capture_budget::EventCaptureMemoryBudget::new(
        64 * 1024,
    ));
    let event = event_capture_budget_retry_event(&budget);
    let (sender, receiver) = mpsc::channel(1);
    let metrics = Arc::new(super::super::retry::UsageEnqueueDispatcherMetrics::default());
    let dispatcher = UsageEnqueueRetryDispatcher {
        senders: vec![sender],
        metrics: Arc::clone(&metrics),
    };
    assert!(dispatcher.schedule(
        queue,
        event,
        "terminal",
        DataLayerError::Redis("failure".to_string())
    ));
    let worker = tokio::spawn(super::super::retry::run_usage_enqueue_retry_worker(
        0,
        config,
        receiver,
        Arc::clone(&metrics),
    ));
    timeout(Duration::from_secs(2), async {
        while metrics.retry_failed_total.load(Ordering::Acquire) == 0 {
            sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("retry starts");
    assert!(budget.retained_bytes() > 0);
    worker.abort();
    assert!(worker.await.expect_err("worker was aborted").is_cancelled());
    assert_eq!(budget.retained_bytes(), 0);
}

#[tokio::test]
async fn event_capture_budget_retry_rejection_and_queued_drop_release_owned_bodies() {
    let budget = Arc::new(crate::event_capture_budget::EventCaptureMemoryBudget::new(
        64 * 1024,
    ));
    let first = event_capture_budget_retry_event(&budget);
    let retained_once = budget.retained_bytes();
    let second = event_capture_budget_retry_event(&budget);
    assert_eq!(budget.retained_bytes(), retained_once * 2);
    let config = UsageRuntimeConfig::default();
    let runner: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let queue = UsageQueue::new(runner, config).expect("queue");
    let (sender, receiver) = mpsc::channel(1);
    let dispatcher = UsageEnqueueRetryDispatcher {
        senders: vec![sender],
        metrics: Arc::new(super::super::retry::UsageEnqueueDispatcherMetrics::default()),
    };
    assert!(dispatcher.schedule(
        queue.clone(),
        first,
        "terminal",
        DataLayerError::Redis("failure".to_string())
    ));
    assert!(!dispatcher.schedule(
        queue,
        second,
        "terminal",
        DataLayerError::Redis("failure".to_string())
    ));
    assert_eq!(budget.retained_bytes(), retained_once);
    drop(receiver);
    assert_eq!(budget.retained_bytes(), 0);
}

#[tokio::test]
async fn disabled_lifecycle_queue_writes_pending_directly() {
    let config = UsageRuntimeConfig {
        enabled: true,
        queue_lifecycle_events: false,
        stream_key: "usage:events:test:lifecycle-disabled".to_string(),
        consumer_group: "usage_consumers_test_lifecycle_disabled".to_string(),
        consumer_block_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let queue_runner: Arc<dyn RuntimeQueueStore> =
        Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let store = CloneQueueConfiguredUsageStore {
        records: Arc::new(Mutex::new(Vec::new())),
        queue: queue_runner,
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-lifecycle-disabled-1".to_string(),
        candidate_id: Some("cand-lifecycle-disabled-1".to_string()),
        provider_name: Some("openai".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"model": "gpt-5"})),
        stream: false,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };

    runtime.record_pending(&store, build_lifecycle_usage_seed(&plan, None));
    sleep(Duration::from_millis(50)).await;

    let records = store.records.lock().expect("records lock");
    let record = records
        .first()
        .expect("disabled lifecycle queue should direct-write pending usage");
    assert_eq!(record.request_id, "req-lifecycle-disabled-1");
    assert_eq!(record.status, "pending");
    assert_eq!(record.billing_status, "pending");
}
