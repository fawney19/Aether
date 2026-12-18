use super::*;

#[tokio::test]
async fn terminal_worker_catches_panic_and_processes_the_next_item() {
    let (sender, receiver) =
        mpsc::unbounded_channel::<Box<dyn super::super::terminal_worker::TerminalExecutionItem>>();
    let worker =
        tokio::spawn(super::super::terminal_worker::run_terminal_execution_worker(receiver));
    assert!(
        sender
            .send(Box::new(PanickingTerminalExecutionItem {
                request_id: "req-terminal-worker-direct-panic".to_string(),
            }))
            .is_ok(),
        "the panic item should enter the worker FIFO"
    );

    let (completion, completed) = tokio::sync::oneshot::channel();
    assert!(
        sender
            .send(Box::new(CompletingTerminalExecutionItem {
                request_id: "req-terminal-worker-direct-next".to_string(),
                completion,
            }))
            .is_ok(),
        "the healthy item should enter the same worker FIFO"
    );
    timeout(Duration::from_secs(1), completed)
        .await
        .expect("the worker should continue after the preceding panic")
        .expect("the healthy item should report completion");

    drop(sender);
    timeout(Duration::from_secs(1), worker)
        .await
        .expect("the terminal worker should stop after its sender closes")
        .expect("the terminal worker should exit normally");
}

#[tokio::test]
async fn failed_terminal_persistence_releases_admission_and_allows_later_attempts() {
    let config = UsageRuntimeConfig {
        enabled: true,
        worker_record_concurrency_limit: Some(1),
        enqueue_retry_workers: 1,
        ..UsageRuntimeConfig::default()
    };
    let upsert_attempts = Arc::new(AtomicUsize::new(0));
    let store = FailingWriteQueueConfiguredUsageStore {
        queue: Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default())),
        upsert_attempts: Arc::clone(&upsert_attempts),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let request_id = "req-terminal-persistence-fail-closed";

    runtime
        .submit_terminal_event(
            &store,
            UsageEvent::new(
                UsageEventType::Completed,
                request_id,
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    status_code: Some(200),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;
    timeout(Duration::from_secs(1), async {
        while upsert_attempts.load(Ordering::Acquire) != 1
            || runtime.metrics_snapshot().terminal_submission_pending != 0
            || runtime.metrics_snapshot().ordered_lifecycle_pending != 0
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the failed terminal persistence attempt should release admission");

    timeout(
        Duration::from_secs(1),
        runtime.record_terminal_event_direct(
            &store,
            UsageEvent::new(
                UsageEventType::Completed,
                request_id,
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    status_code: Some(200),
                    ..UsageEventData::default()
                },
            ),
        ),
    )
    .await
    .expect("a later terminal attempt must not remain behind a failed write");
    assert_eq!(
        upsert_attempts.load(Ordering::Acquire),
        2,
        "the later direct caller should receive its own bounded write attempt"
    );
    // Direct persistence can finish before the submission worker joins the
    // barrier handoff and accounts for its completed slot.
    timeout(Duration::from_secs(1), async {
        loop {
            let snapshot = runtime.metrics_snapshot();
            let submission = &runtime.lifecycle_submission.state;
            if snapshot.terminal_submission_pending == 0
                && snapshot.ordered_lifecycle_pending == 0
                && snapshot.lifecycle_submission_pending == 0
                && submission.admission.available_permits() == submission.capacity
            {
                break;
            }
            sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("failed terminal submission accounting and admission should drain");
    let snapshot = runtime.metrics_snapshot();
    assert_eq!(snapshot.terminal_submission_pending, 0);
    assert_eq!(snapshot.ordered_lifecycle_pending, 0);
    assert_eq!(snapshot.lifecycle_submission_pending, 0);
}

#[tokio::test]
async fn terminal_worker_panic_releases_admission_without_stopping_the_shard() {
    let config = UsageRuntimeConfig {
        enabled: true,
        worker_record_concurrency_limit: Some(1),
        enqueue_retry_workers: 1,
        ..UsageRuntimeConfig::default()
    };
    let records = Arc::new(Mutex::new(Vec::new()));
    let policy_reads = Arc::new(AtomicUsize::new(0));
    let remaining_policy_panics = Arc::new(AtomicUsize::new(1));
    let store = PanicOncePolicyQueueConfiguredUsageStore {
        inner: CloneQueueConfiguredUsageStore {
            records: Arc::clone(&records),
            queue: Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default())),
        },
        remaining_policy_panics: Arc::clone(&remaining_policy_panics),
        policy_reads: Arc::clone(&policy_reads),
    };
    let runtime = UsageRuntime::new(config).expect("usage runtime should build");
    let failed_request_id = "req-terminal-worker-panic-fail-closed";

    runtime
        .submit_terminal_event(
            &store,
            UsageEvent::new(
                UsageEventType::Completed,
                failed_request_id,
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    status_code: Some(200),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;

    timeout(Duration::from_secs(1), async {
        while policy_reads.load(Ordering::Acquire) == 0
            || runtime.metrics_snapshot().terminal_submission_pending != 0
            || runtime.metrics_snapshot().ordered_lifecycle_pending != 0
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the first terminal item should panic and release admission");

    timeout(
        Duration::from_secs(1),
        runtime.record_terminal_event_direct(
            &store,
            UsageEvent::new(
                UsageEventType::Completed,
                failed_request_id,
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    status_code: Some(200),
                    ..UsageEventData::default()
                },
            ),
        ),
    )
    .await
    .expect("a later attempt for the panicked request should make progress");

    let healthy_request_id = "req-terminal-worker-panic-healthy";
    runtime
        .submit_terminal_event(
            &store,
            UsageEvent::new(
                UsageEventType::Completed,
                healthy_request_id,
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    status_code: Some(200),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;
    runtime
        .record_terminal_event_direct(
            &store,
            UsageEvent::new(
                UsageEventType::Completed,
                healthy_request_id,
                UsageEventData {
                    provider_name: "openai".to_string(),
                    model: "gpt-5".to_string(),
                    status_code: Some(200),
                    ..UsageEventData::default()
                },
            ),
        )
        .await;

    assert_eq!(remaining_policy_panics.load(Ordering::Acquire), 0);
    {
        let records = records.lock().expect("records lock");
        assert_eq!(
            records
                .iter()
                .filter(|record| record.request_id == healthy_request_id)
                .count(),
            2,
            "the same terminal shard should continue processing healthy requests"
        );
        assert!(
            records
                .iter()
                .filter(|record| record.request_id == failed_request_id)
                .count()
                == 1,
            "only the later healthy attempt should persist for the panicked request"
        );
    }
    // The final direct attempt also submits a barrier whose worker may
    // account for completion after the persistence call has returned.
    timeout(Duration::from_secs(1), async {
        loop {
            let snapshot = runtime.metrics_snapshot();
            let submission = &runtime.lifecycle_submission.state;
            if snapshot.terminal_submission_pending == 0
                && snapshot.ordered_lifecycle_pending == 0
                && snapshot.lifecycle_submission_pending == 0
                && submission.admission.available_permits() == submission.capacity
            {
                break;
            }
            sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("panicked terminal submission accounting and admission should drain");
    let snapshot = runtime.metrics_snapshot();
    assert_eq!(snapshot.terminal_submission_pending, 0);
    assert_eq!(snapshot.ordered_lifecycle_pending, 0);
    assert_eq!(snapshot.lifecycle_submission_pending, 0);
}
