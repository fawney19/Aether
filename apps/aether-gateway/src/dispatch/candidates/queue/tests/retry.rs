use super::*;

#[tokio::test]
async fn retry_backoff_is_lane_scoped_and_does_not_block_active_writes() {
    let recorder = Arc::new(RecordingBatchRequestCandidateRepository::default());
    recorder.fail_next_batch();
    let repository: Arc<dyn RequestCandidateWriteRepository> = recorder.clone();
    let config = RequestCandidateQueueConfig::default();
    let metrics = RequestCandidateQueueMetrics::default();
    metrics.pending_current.store(2, Ordering::Release);
    metrics.priority_pending_current.store(1, Ordering::Release);
    metrics.active_pending_current.store(1, Ordering::Release);
    let mut normal_batch = vec![record(
        "normal-retry",
        0,
        0,
        RequestCandidateStatus::Available,
    )];
    let mut active_batch = vec![record(
        "active-healthy",
        0,
        0,
        RequestCandidateStatus::Pending,
    )];

    flush_batch(
        &repository,
        &config,
        &metrics,
        None,
        0,
        RequestCandidateQueueLane::Normal,
        &mut normal_batch,
        None,
    )
    .await;

    assert_eq!(normal_batch.len(), 1);
    {
        let retry_states = metrics
            .retry_states
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert_eq!(
            retry_states
                .get(&(0, RequestCandidateQueueLane::Normal))
                .map(|state| state.attempt),
            Some(1)
        );
        assert!(!retry_states.contains_key(&(0, RequestCandidateQueueLane::Active)));
    }
    assert!(request_candidate_retry_is_ready(
        &metrics,
        0,
        RequestCandidateQueueLane::Active
    ));

    flush_batch(
        &repository,
        &config,
        &metrics,
        None,
        0,
        RequestCandidateQueueLane::Active,
        &mut active_batch,
        None,
    )
    .await;

    assert!(active_batch.is_empty());
    assert_eq!(
        recorder
            .inner
            .list_by_request_id("active-healthy")
            .await
            .expect("active candidate lookup should succeed")
            .len(),
        1
    );
}

#[test]
fn retry_backoff_uses_bounded_equal_jitter() {
    let metrics = RequestCandidateQueueMetrics::default();
    let first = request_candidate_retry_delay(&metrics, 0, RequestCandidateQueueLane::Normal);
    let second = request_candidate_retry_delay(&metrics, 0, RequestCandidateQueueLane::Normal);
    assert!((Duration::from_millis(50)..=Duration::from_millis(100)).contains(&first));
    assert!((Duration::from_millis(100)..=Duration::from_millis(200)).contains(&second));

    let mut capped = second;
    for _ in 0..16 {
        capped = request_candidate_retry_delay(&metrics, 0, RequestCandidateQueueLane::Normal);
    }
    assert!((Duration::from_secs(15)..=Duration::from_secs(30)).contains(&capped));
}

#[tokio::test]
async fn retry_deadline_wakes_worker_before_a_long_flush_interval() {
    let repository = Arc::new(RecordingBatchRequestCandidateRepository::default());
    repository.fail_next_batch();
    let runtime = RequestCandidateQueueRuntime::spawn(
        repository.clone(),
        RequestCandidateQueueConfig {
            mode: super::super::RequestCandidateWriteMode::Async,
            capacity: 4,
            batch_size: 1,
            db_batch_size: 1,
            flush_interval: Duration::from_secs(5),
            workers: 1,
            db_write_concurrency_limit: None,
            full_policy: super::super::RequestCandidateQueueFullPolicy::Drop,
        },
    );

    runtime
        .enqueue_or_fallback(record(
            "deadline-wakeup",
            0,
            0,
            RequestCandidateStatus::Available,
        ))
        .await
        .expect("candidate should enter the normal queue");

    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if repository
                .inner
                .list_by_request_id("deadline-wakeup")
                .await
                .expect("candidate lookup should succeed")
                .len()
                == 1
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("retry deadline should wake the worker before the five-second ticker");
    assert_eq!(repository.batches().len(), 2);
    assert_eq!(runtime.metrics.pending_current.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn permanent_poison_isolated_without_blocking_healthy_batch_records() {
    let recorder = Arc::new(PoisonPendingRequestCandidateRepository::default());
    let repository: Arc<dyn RequestCandidateWriteRepository> = recorder.clone();
    let config = RequestCandidateQueueConfig {
        db_batch_size: 512,
        ..RequestCandidateQueueConfig::default()
    };
    let metrics = RequestCandidateQueueMetrics::default();
    metrics.pending_current.store(12, Ordering::Release);
    metrics
        .priority_pending_current
        .store(12, Ordering::Release);
    metrics.active_pending_current.store(12, Ordering::Release);
    let admission = Semaphore::new(0);
    let mut batch = (0..12)
        .map(|index| {
            let request_id = if index == 5 {
                "poison".to_string()
            } else {
                format!("healthy-{index}")
            };
            record(&request_id, 0, 0, RequestCandidateStatus::Pending)
        })
        .collect::<Vec<_>>();

    flush_batch(
        &repository,
        &config,
        &metrics,
        None,
        0,
        RequestCandidateQueueLane::Active,
        &mut batch,
        Some(&admission),
    )
    .await;

    assert!(batch.is_empty(), "permanent poison must not be requeued");
    assert_eq!(admission.available_permits(), 12);
    assert_eq!(metrics.pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.priority_pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.active_pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.flushed_total.load(Ordering::Acquire), 11);
    assert_eq!(metrics.flush_failed_total.load(Ordering::Acquire), 1);
    assert_eq!(metrics.permanent_dropped_total.load(Ordering::Acquire), 1);
    assert!(recorder.poison_attempts.load(Ordering::Acquire) <= 5);
    assert!(recorder.attempts.load(Ordering::Acquire) <= 9);
    assert!(recorder
        .inner
        .list_by_request_id("poison")
        .await
        .expect("poison lookup should succeed")
        .is_empty());
    for index in 0..12 {
        if index == 5 {
            continue;
        }
        let request_id = format!("healthy-{index}");
        assert_eq!(
            recorder
                .inner
                .list_by_request_id(&request_id)
                .await
                .expect("healthy candidate lookup should succeed")
                .len(),
            1
        );
    }
}

#[tokio::test]
async fn global_database_error_short_circuits_the_entire_flush_batch() {
    let recorder = Arc::new(GlobalFailureRequestCandidateRepository::default());
    let repository: Arc<dyn RequestCandidateWriteRepository> = recorder.clone();
    let config = RequestCandidateQueueConfig {
        db_batch_size: 1,
        ..RequestCandidateQueueConfig::default()
    };
    let metrics = RequestCandidateQueueMetrics::default();
    metrics.pending_current.store(12, Ordering::Release);
    metrics
        .priority_pending_current
        .store(12, Ordering::Release);
    metrics.active_pending_current.store(12, Ordering::Release);
    let admission = Semaphore::new(0);
    let mut batch = (0..12)
        .map(|index| {
            record(
                &format!("global-failure-{index}"),
                0,
                0,
                RequestCandidateStatus::Pending,
            )
        })
        .collect::<Vec<_>>();

    flush_batch(
        &repository,
        &config,
        &metrics,
        None,
        0,
        RequestCandidateQueueLane::Active,
        &mut batch,
        Some(&admission),
    )
    .await;

    assert!(batch.is_empty());
    assert_eq!(recorder.attempts.load(Ordering::Acquire), 1);
    assert_eq!(admission.available_permits(), 12);
    assert_eq!(metrics.pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.priority_pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.active_pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.flush_failed_total.load(Ordering::Acquire), 12);
    assert_eq!(metrics.permanent_dropped_total.load(Ordering::Acquire), 12);
}

#[tokio::test]
async fn permanent_pending_poison_does_not_block_same_slot_terminal_record() {
    let recorder = Arc::new(PoisonPendingRequestCandidateRepository::default());
    let repository: Arc<dyn RequestCandidateWriteRepository> = recorder.clone();
    let config = RequestCandidateQueueConfig::default();
    let metrics = RequestCandidateQueueMetrics::default();
    metrics.pending_current.store(3, Ordering::Release);
    metrics.priority_pending_current.store(3, Ordering::Release);
    metrics.active_pending_current.store(3, Ordering::Release);
    let mut batch = vec![
        record("poison", 0, 0, RequestCandidateStatus::Pending),
        record("poison", 0, 0, RequestCandidateStatus::Pending),
        record("poison", 0, 0, RequestCandidateStatus::Success),
    ];

    flush_batch(
        &repository,
        &config,
        &metrics,
        None,
        0,
        RequestCandidateQueueLane::Active,
        &mut batch,
        None,
    )
    .await;

    assert!(batch.is_empty());
    assert_eq!(metrics.permanent_dropped_total.load(Ordering::Acquire), 2);
    assert_eq!(metrics.flushed_total.load(Ordering::Acquire), 1);
    assert_eq!(metrics.pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.priority_pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.active_pending_current.load(Ordering::Acquire), 0);
    let stored = recorder
        .inner
        .list_by_request_id("poison")
        .await
        .expect("terminal candidate lookup should succeed");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].status, RequestCandidateStatus::Success);
}

#[test]
fn candidate_write_errors_distinguish_permanent_data_from_transient_failures() {
    assert_eq!(
        request_candidate_write_error_disposition(&DataLayerError::Postgres(
            "error returned from database: unsupported Unicode escape sequence".to_string()
        )),
        RequestCandidateWriteErrorDisposition::IsolateRecord
    );
    assert_eq!(
        request_candidate_write_error_disposition(&DataLayerError::Postgres(
            "invalid input syntax (SQLSTATE 22P05)".to_string()
        )),
        RequestCandidateWriteErrorDisposition::IsolateRecord
    );
    assert_eq!(
        request_candidate_write_error_disposition(&DataLayerError::Postgres(
            "serialization failure (SQLSTATE 40001)".to_string()
        )),
        RequestCandidateWriteErrorDisposition::Retry
    );
    assert_eq!(
        request_candidate_write_error_disposition(&DataLayerError::TimedOut(
            "postgres acquire".to_string()
        )),
        RequestCandidateWriteErrorDisposition::Retry
    );
    assert_eq!(
        request_candidate_write_error_disposition(&DataLayerError::InvalidInput(
            "bad candidate".to_string()
        )),
        RequestCandidateWriteErrorDisposition::IsolateRecord
    );
    assert_eq!(
        request_candidate_write_error_disposition(&DataLayerError::InvalidConfiguration(
            "database unavailable by configuration".to_string()
        )),
        RequestCandidateWriteErrorDisposition::DropBatch
    );
    for sqlstate in ["28P01", "42P01", "0A000"] {
        assert_eq!(
            request_candidate_write_error_disposition(&DataLayerError::Postgres(format!(
                "non-retryable database failure (SQLSTATE {sqlstate})"
            ))),
            RequestCandidateWriteErrorDisposition::DropBatch
        );
    }
    for sqlstate in ["21000", "44000"] {
        assert_eq!(
            request_candidate_write_error_disposition(&DataLayerError::Postgres(format!(
                "record-specific database failure (SQLSTATE {sqlstate})"
            ))),
            RequestCandidateWriteErrorDisposition::IsolateRecord
        );
    }
    for malformed in [
        "invalid input (SQLSTATE 22P05) trailing",
        "invalid input (SQLSTATE 22p05)",
        "invalid input (SQLSTATE 22P0)",
        "invalid input (SQLSTATE 22P050)",
    ] {
        assert_eq!(
            request_candidate_write_error_disposition(&DataLayerError::Postgres(
                malformed.to_string()
            )),
            RequestCandidateWriteErrorDisposition::Retry
        );
    }
}

#[tokio::test]
async fn failed_pending_stage_blocks_and_retries_later_lifecycle_stages() {
    let recorder = Arc::new(RecordingBatchRequestCandidateRepository::default());
    recorder.fail_next_batch();
    let repository: Arc<dyn RequestCandidateWriteRepository> = recorder.clone();
    let config = RequestCandidateQueueConfig {
        db_batch_size: 512,
        ..RequestCandidateQueueConfig::default()
    };
    let metrics = RequestCandidateQueueMetrics::default();
    metrics.pending_current.store(3, Ordering::Release);
    metrics.priority_pending_current.store(3, Ordering::Release);
    let mut batch = vec![
        record("retry-order", 0, 0, RequestCandidateStatus::Pending),
        record("retry-order", 0, 0, RequestCandidateStatus::Streaming),
        record("retry-order", 0, 0, RequestCandidateStatus::Success),
    ];

    flush_batch(
        &repository,
        &config,
        &metrics,
        None,
        0,
        RequestCandidateQueueLane::Active,
        &mut batch,
        None,
    )
    .await;

    let first_attempts = recorder.batches();
    assert_eq!(first_attempts.len(), 1);
    assert_eq!(first_attempts[0][0].status, RequestCandidateStatus::Pending);
    assert_eq!(batch.len(), 3);
    assert_eq!(batch[0].status, RequestCandidateStatus::Pending);
    assert_eq!(batch[1].status, RequestCandidateStatus::Streaming);
    assert_eq!(batch[2].status, RequestCandidateStatus::Success);
    assert_eq!(metrics.pending_current.load(Ordering::Acquire), 3);
    assert_eq!(metrics.priority_pending_current.load(Ordering::Acquire), 3);
    assert_eq!(metrics.flush_failed_total.load(Ordering::Acquire), 1);

    let retry_not_before = metrics
        .retry_states
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&(0, RequestCandidateQueueLane::Active))
        .expect("active retry state should be scheduled")
        .retry_not_before;
    tokio::time::sleep_until(retry_not_before).await;
    assert!(request_candidate_retry_is_ready(
        &metrics,
        0,
        RequestCandidateQueueLane::Active
    ));

    flush_batch(
        &repository,
        &config,
        &metrics,
        None,
        0,
        RequestCandidateQueueLane::Active,
        &mut batch,
        None,
    )
    .await;

    let attempts = recorder.batches();
    assert_eq!(attempts.len(), 4);
    assert_eq!(attempts[1][0].status, RequestCandidateStatus::Pending);
    assert_eq!(attempts[2][0].status, RequestCandidateStatus::Streaming);
    assert_eq!(attempts[3][0].status, RequestCandidateStatus::Success);
    assert!(batch.is_empty());
    assert_eq!(metrics.pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.priority_pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.flushed_total.load(Ordering::Acquire), 3);
    assert_eq!(metrics.priority_flushed_total.load(Ordering::Acquire), 3);
}

#[tokio::test]
async fn failed_active_retry_keeps_terminal_barrier_closed() {
    let repository = Arc::new(FailThenBlockPendingRetryRequestCandidateRepository::default());
    let runtime = RequestCandidateQueueRuntime::spawn(
        repository.clone(),
        RequestCandidateQueueConfig {
            mode: super::super::RequestCandidateWriteMode::Async,
            capacity: 16,
            batch_size: 16,
            db_batch_size: 16,
            flush_interval: Duration::from_millis(10),
            workers: 1,
            db_write_concurrency_limit: None,
            full_policy: super::super::RequestCandidateQueueFullPolicy::Sync,
        },
    );

    for status in [
        RequestCandidateStatus::Pending,
        RequestCandidateStatus::Streaming,
        RequestCandidateStatus::Success,
    ] {
        runtime
            .try_enqueue_priority_status(record("barrier-retry", 0, 0, status))
            .expect("lifecycle status should enter its split lane");
    }

    tokio::time::timeout(Duration::from_secs(1), repository.retry_started.notified())
        .await
        .expect("pending retry should start after the injected failure");
    assert_eq!(
        runtime
            .metrics
            .terminal_barrier_pending
            .load(Ordering::Acquire),
        1
    );
    assert_eq!(
        runtime
            .metrics
            .terminal_pending_current
            .load(Ordering::Acquire),
        1
    );
    assert!(repository
        .batches
        .lock()
        .expect("pending retry batch recorder lock")
        .iter()
        .flatten()
        .all(|candidate| candidate.status == RequestCandidateStatus::Pending));

    repository.release_retry.notify_one();
    tokio::time::timeout(Duration::from_secs(2), async {
        while runtime.metrics.pending_current.load(Ordering::Acquire) != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("active retry and terminal lane should drain");

    let statuses = repository
        .batches
        .lock()
        .expect("pending retry batch recorder lock")
        .iter()
        .flatten()
        .map(|candidate| candidate.status)
        .collect::<Vec<_>>();
    assert_eq!(
        statuses,
        vec![
            RequestCandidateStatus::Pending,
            RequestCandidateStatus::Pending,
            RequestCandidateStatus::Streaming,
            RequestCandidateStatus::Success,
        ]
    );
    assert_eq!(
        runtime
            .metrics
            .active_pending_current
            .load(Ordering::Acquire),
        0
    );
    assert_eq!(
        runtime
            .metrics
            .terminal_pending_current
            .load(Ordering::Acquire),
        0
    );
    assert_eq!(
        runtime
            .metrics
            .terminal_barrier_pending
            .load(Ordering::Acquire),
        0
    );
}

#[tokio::test]
async fn global_abort_counts_prior_retry_and_blocked_source_records_exactly() {
    let recorder = Arc::new(RetryThenGlobalFailureRequestCandidateRepository::default());
    let repository: Arc<dyn RequestCandidateWriteRepository> = recorder.clone();
    let config = RequestCandidateQueueConfig::default();
    let metrics = RequestCandidateQueueMetrics::default();
    metrics.pending_current.store(4, Ordering::Release);
    metrics.priority_pending_current.store(4, Ordering::Release);
    metrics.active_pending_current.store(4, Ordering::Release);
    let admission = Semaphore::new(0);
    let mut batch = vec![
        record("retry-then-global", 0, 0, RequestCandidateStatus::Pending),
        record("retry-then-global", 0, 0, RequestCandidateStatus::Pending),
        record("retry-then-global", 0, 0, RequestCandidateStatus::Streaming),
        record("global-trigger", 0, 0, RequestCandidateStatus::Streaming),
    ];

    flush_batch(
        &repository,
        &config,
        &metrics,
        None,
        0,
        RequestCandidateQueueLane::Active,
        &mut batch,
        Some(&admission),
    )
    .await;

    assert!(batch.is_empty());
    assert_eq!(recorder.attempts.load(Ordering::Acquire), 2);
    assert_eq!(admission.available_permits(), 4);
    assert_eq!(metrics.pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.priority_pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.active_pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.flush_failed_total.load(Ordering::Acquire), 4);
    assert_eq!(metrics.permanent_dropped_total.load(Ordering::Acquire), 4);
}
