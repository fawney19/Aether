use super::*;

fn terminal_seed_capture_test_seeds(
    request_id: &str,
    padding_bytes: usize,
) -> (TerminalUsageContextSeed, SyncTerminalUsagePayloadSeed) {
    let (_, mut payload) = sync_terminal_test_seeds(request_id);
    let provider_request = json!({
        "model": "gpt-5.6-sol", "reasoning": {"effort": "medium"},
        "service_tier": "priority", "prompt": "retained request facts"
    });
    let mut plan = terminal_test_plan(request_id);
    plan.model_name = Some("gpt-5.6-sol".to_string());
    plan.body = RequestBody::from_json(provider_request.clone());
    let report_context = json!({
        "original_request_body": {"reasoning": {"effort": "high"}},
        "provider_request_body": provider_request,
    });
    let context = build_terminal_usage_context_seed(&plan, Some(&report_context));
    payload.provider_response_full = Some(json!({
        "id": request_id,
        "output": "x".repeat(padding_bytes),
        "service_tier": "default",
        "usage": {"input_tokens": 100, "output_tokens": 500, "total_tokens": 600}
    }));
    (context, payload)
}

#[tokio::test]
async fn terminal_seed_capture_budget_zero_preserves_sync_facts_and_explicit_zero() {
    for tokens in [0, 100] {
        let (context, mut payload) = terminal_seed_capture_test_seeds("seed-budget-sync", 4096);
        payload.provider_response_full.as_mut().unwrap()["usage"] = json!({
            "input_tokens": tokens, "output_tokens": tokens, "total_tokens": 2 * tokens
        });
        let mut expected = crate::build_terminal_usage_event_from_seed(
            crate::build_sync_terminal_usage_seed(context.clone(), payload.clone()),
        )
        .expect("original terminal event");
        let budget = Arc::new(crate::event_capture_budget::EventCaptureMemoryBudget::new(
            0,
        ));
        let prepared = LifecycleTerminalUsageSeed::Sync {
            context,
            payload,
            capture: None,
        }
        .prepare_capture_memory(Arc::clone(&budget));
        assert!(matches!(
            prepared,
            LifecycleTerminalUsageSeed::Prepared { .. }
        ));
        let event = prepared
            .build("seed-budget-sync")
            .await
            .expect("prepared event");
        super::super::prepare_event_capture_memory(&mut expected, Arc::clone(&budget));
        assert_eq!(event.event_type, expected.event_type);
        assert_eq!(event.data, expected.data);
        assert_eq!(event.data.input_tokens, Some(tokens));
        assert_eq!(event.data.output_tokens, Some(tokens));
        assert_eq!(event.data.total_tokens, Some(2 * tokens));
        assert!(event.data.request_body.is_none());
        assert!(event.data.provider_request_body.is_none());
        assert!(event.data.response_body.is_none());
        assert!(event.data.client_response_body.is_none());
        assert_eq!(
            event.data.response_body_state,
            Some(UsageBodyCaptureState::Truncated)
        );
        let metadata = event.data.request_metadata.as_ref().expect("billing facts");
        assert_eq!(metadata["requested_reasoning_effort"], "high");
        assert_eq!(metadata["provider_reasoning_effort"], "medium");
        assert_eq!(metadata["provider_service_tier"], "priority");
        assert_eq!(metadata["provider_actual_service_tier"], "default");
        assert_eq!(metadata["provider_cache_ttl_minutes"], 30);
        assert_eq!(budget.retained_bytes(), 0);
    }
}

#[tokio::test]
async fn terminal_seed_capture_budget_zero_preserves_image_estimates_and_dimensions() {
    let (mut context, mut payload) = terminal_seed_capture_test_seeds("seed-budget-image", 0);
    context.client_contract = "openai:image".to_string();
    context.provider_contract = "openai:image".to_string();
    context.request_type = "image".to_string();
    context.provider_request = Some(json!({
        "model": "gpt-image-2", "prompt": "Draw a red kite", "n": 1,
        "size": "1024x1024", "quality": "high", "output_format": "png"
    }));
    payload.provider_response_full = Some(json!({
        "data": [{"b64_json": "x".repeat(4096)}, {"b64_json": "y".repeat(4096)}]
    }));
    let expected = crate::build_terminal_usage_event_from_seed(
        crate::build_sync_terminal_usage_seed(context.clone(), payload.clone()),
    )
    .expect("original image event");
    let budget = Arc::new(crate::event_capture_budget::EventCaptureMemoryBudget::new(
        0,
    ));
    let event = LifecycleTerminalUsageSeed::Sync {
        context,
        payload,
        capture: None,
    }
    .prepare_capture_memory(Arc::clone(&budget))
    .build("seed-budget-image")
    .await
    .expect("image event");
    assert_eq!(event.event_type, UsageEventType::Completed);
    assert_eq!(event.data.input_tokens, expected.data.input_tokens);
    assert!(event.data.input_tokens.unwrap_or_default() > 0);
    assert_eq!(event.data.total_tokens, expected.data.total_tokens);
    let metadata = event
        .data
        .request_metadata
        .as_ref()
        .expect("image dimensions");
    assert_eq!(metadata["dimensions"]["image_count"], 2);
    assert_eq!(metadata["dimensions"]["image_size"], "1024x1024");
    assert_eq!(metadata["dimensions"]["image_quality"], "high");
    assert_eq!(metadata["dimensions"]["image_output_format"], "png");
    assert!(event.data.response_body.is_none());
    assert!(event.data.provider_request_body.is_none());
    assert_eq!(budget.retained_bytes(), 0);
}

#[tokio::test]
async fn terminal_seed_capture_budget_zero_preserves_stream_terminal_evidence() {
    for (failed, cancelled) in [(false, false), (true, false), (false, true)] {
        let (mut context, _) = terminal_seed_capture_test_seeds("seed-budget-stream", 0);
        context.is_stream = true;
        let provider_response_full = Some(json!({
            "chunks": [{
                "type": if failed { "response.failed" } else { "response.completed" },
                "response": {
                    "status": if failed { "failed" } else { "completed" },
                    "service_tier": "default",
                    "usage": {"input_tokens": 100, "output_tokens": 500, "total_tokens": 600},
                    "error": if failed { json!({"message": "provider refused"}) } else { json!(null) }
                }
            }]
        }));
        let payload = crate::StreamTerminalUsagePayloadSeed {
            report_kind: "openai_responses_stream_success".to_string(),
            status_code: if cancelled { 499 } else { 200 },
            response_time_ms: Some(12),
            first_byte_time_ms: Some(3),
            provider_response_headers: None,
            client_response_headers: None,
            provider_response_full,
            provider_response_body_state: Some(UsageBodyCaptureState::Inline),
            client_response: None,
            client_response_body_state: Some(UsageBodyCaptureState::None),
            standardized_usage: None,
            provider_actual_service_tier: Some("default".to_string()),
            observed_stream_finish: Some(true),
            terminal_error_message: None,
            capture_metadata: None,
        };
        let mut expected = crate::build_terminal_usage_event_from_seed(
            crate::build_stream_terminal_usage_seed(context.clone(), payload.clone(), cancelled),
        )
        .expect("original stream event");
        let budget = Arc::new(crate::event_capture_budget::EventCaptureMemoryBudget::new(
            0,
        ));
        let event = LifecycleTerminalUsageSeed::Stream {
            context,
            payload,
            cancelled,
            capture: None,
        }
        .prepare_capture_memory(Arc::clone(&budget))
        .build("seed-budget-stream")
        .await
        .expect("stream event");
        super::super::prepare_event_capture_memory(&mut expected, Arc::clone(&budget));
        assert_eq!(event.event_type, expected.event_type);
        assert_eq!(event.data, expected.data);
        assert_eq!(event.data.input_tokens, Some(100));
        assert_eq!(event.data.output_tokens, Some(500));
        assert_eq!(event.data.first_byte_time_ms, Some(3));
        assert_eq!(
            event.event_type,
            if cancelled {
                UsageEventType::Cancelled
            } else if failed {
                UsageEventType::Failed
            } else {
                UsageEventType::Completed
            }
        );
        if failed {
            assert_eq!(
                event.data.error_message.as_deref(),
                Some("provider refused")
            );
        }
        assert!(event.data.response_body.is_none());
        assert_eq!(budget.retained_bytes(), 0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn terminal_seed_capture_budget_bounds_concurrent_seeds_and_transfers_to_events() {
    const COUNT: usize = 12;
    const LIMIT: usize = 96 * 1024;
    let budget = Arc::new(crate::event_capture_budget::EventCaptureMemoryBudget::new(
        LIMIT,
    ));
    let barrier = Arc::new(tokio::sync::Barrier::new(COUNT));
    let mut tasks = Vec::new();
    for index in 0..COUNT {
        let (context, payload) =
            terminal_seed_capture_test_seeds(&format!("seed-budget-{index}"), 32 * 1024);
        let budget = Arc::clone(&budget);
        let barrier = Arc::clone(&barrier);
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            LifecycleTerminalUsageSeed::Sync {
                context,
                payload,
                capture: None,
            }
            .prepare_capture_memory(budget)
        }));
    }
    let mut seeds = Vec::new();
    for task in tasks {
        seeds.push(task.await.expect("concurrent seed preparation"));
    }
    let retained = budget.retained_bytes();
    assert!(retained > 0 && retained <= LIMIT);
    assert!(seeds
        .iter()
        .any(|seed| matches!(seed, LifecycleTerminalUsageSeed::Prepared { .. })));
    let mut events = Vec::new();
    for seed in seeds {
        let event = seed.build("seed-budget").await.expect("terminal event");
        assert_eq!(event.data.input_tokens, Some(100));
        assert_eq!(event.data.output_tokens, Some(500));
        events.push(event);
    }
    assert_eq!(
        budget.retained_bytes(),
        retained,
        "ownership transfer must not drop or duplicate reservations"
    );
    drop(events);
    assert_eq!(budget.retained_bytes(), 0);

    let (context, payload) = terminal_seed_capture_test_seeds("seed-budget-dropped", 4096);
    let queued = LifecycleTerminalUsageSeed::Sync {
        context,
        payload,
        capture: None,
    }
    .prepare_capture_memory(Arc::clone(&budget));
    assert!(budget.retained_bytes() > 0);
    drop(queued);
    assert_eq!(
        budget.retained_bytes(),
        0,
        "dropping an unbuilt seed releases its bodies"
    );
}

#[tokio::test]
async fn terminal_seed_capture_budget_cancellation_keeps_running_blocking_build_reserved() {
    let budget = Arc::new(crate::event_capture_budget::EventCaptureMemoryBudget::new(
        64 * 1024,
    ));
    let body = json!({"diagnostic": "x".repeat(4096)});
    let capture = super::super::terminal_seed::TerminalSeedCaptureRetention::try_reserve(
        [Some(&body), None, None, None],
        Arc::clone(&budget),
    );
    let retained = budget.retained_bytes();
    assert!(retained > 0);
    let (started, started_rx) = tokio::sync::oneshot::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    let building = tokio::spawn(
        super::super::terminal_seed::build_terminal_usage_event_offthread(capture, move || {
            let _ = started.send(());
            release_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .expect("release blocking builder");
            Ok(UsageEvent::new(
                UsageEventType::Completed,
                "seed-budget-cancel",
                UsageEventData {
                    response_body: Some(body),
                    ..UsageEventData::default()
                },
            ))
        }),
    );
    timeout(Duration::from_secs(1), started_rx)
        .await
        .expect("builder started")
        .expect("start signal");
    building.abort();
    assert!(building
        .await
        .expect_err("cancelled wrapper")
        .is_cancelled());
    assert_eq!(
        budget.retained_bytes(),
        retained,
        "spawn_blocking survives cancellation of the caller"
    );
    release.send(()).expect("release owned builder");
    timeout(Duration::from_secs(2), async {
        while budget.retained_bytes() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("detached blocking result drops its body and reservation");

    let body = json!({"diagnostic": "x".repeat(4096)});
    let capture = super::super::terminal_seed::TerminalSeedCaptureRetention::try_reserve(
        [Some(&body), None, None, None],
        Arc::clone(&budget),
    );
    let result =
        super::super::terminal_seed::build_terminal_usage_event_offthread(capture, move || {
            drop(body);
            panic!("forced terminal seed builder panic")
        })
        .await;
    assert!(result.is_err());
    assert_eq!(budget.retained_bytes(), 0);
}

#[tokio::test]
async fn terminal_seed_capture_budget_bounds_admission_backlog_and_preserves_failed_build_progress()
{
    const COUNT: usize = 12;
    for limit in [0, 96 * 1024] {
        let config = UsageRuntimeConfig {
            enabled: true,
            terminal_submission_max_in_flight: 1,
            ..UsageRuntimeConfig::default()
        };
        let runtime = UsageRuntime::new(config).expect("usage runtime");
        let store = CloneQueueConfiguredUsageStore {
            records: Arc::new(Mutex::new(Vec::new())),
            queue: Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default())),
        };
        let budget = Arc::new(crate::event_capture_budget::EventCaptureMemoryBudget::new(
            limit,
        ));
        let held = runtime
            .terminal_submission_state
            .acquire()
            .await
            .expect("hold terminal admission");
        runtime
            .dispatch_terminal_seed(
                &store,
                "seed-budget-build-error".to_string(),
                LifecycleTerminalUsageSeed::Prepared {
                    kind: super::super::terminal_seed::TerminalSeedKind::Sync,
                    result: Err(DataLayerError::UnexpectedValue(
                        "forced prepared builder failure".to_string(),
                    )),
                },
            )
            .await;
        for index in 0..COUNT {
            let request_id = format!("seed-budget-backlog-{index}");
            let (context, payload) = terminal_seed_capture_test_seeds(&request_id, 32 * 1024);
            let seed = LifecycleTerminalUsageSeed::Sync {
                context,
                payload,
                capture: None,
            }
            .prepare_capture_memory(Arc::clone(&budget));
            runtime
                .dispatch_terminal_seed(&store, request_id, seed)
                .await;
        }
        timeout(Duration::from_secs(2), async {
            while runtime.metrics_snapshot().terminal_submission_pending < COUNT + 1 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("all seeds wait behind terminal admission");
        assert!(budget.retained_bytes() <= limit);
        assert_eq!(budget.retained_bytes() > 0, limit > 0);
        assert!(budget.downgraded_total() > 0);
        assert!(
            store.records.lock().unwrap().is_empty(),
            "no persistence before admission"
        );
        drop(held);
        timeout(Duration::from_secs(5), async {
            loop {
                let snapshot = runtime.metrics_snapshot();
                if store.records.lock().unwrap().len() == COUNT
                    && snapshot.terminal_submission_pending == 0
                    && snapshot.lifecycle_submission_pending == 0
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("failed build releases its permit and every later terminal persists");
        let records = store.records.lock().unwrap();
        for record in records.iter() {
            assert_eq!(record.status, "completed");
            assert_eq!(record.input_tokens, Some(100));
            assert_eq!(record.output_tokens, Some(500));
            assert_eq!(record.total_tokens, Some(600));
            assert!(
                record.response_body.is_none(),
                "default Basic policy still applies at its original position"
            );
        }
        assert_eq!(budget.retained_bytes(), 0);
        assert_eq!(runtime.metrics_snapshot().terminal_submission_in_flight, 0);
    }
}
