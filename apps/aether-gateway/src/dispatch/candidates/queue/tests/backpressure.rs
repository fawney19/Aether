use super::*;

#[tokio::test]
async fn async_queue_flushes_enqueued_records() {
    let repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let runtime = RequestCandidateQueueRuntime::spawn(
        repository.clone(),
        RequestCandidateQueueConfig {
            mode: super::super::RequestCandidateWriteMode::Async,
            capacity: 16,
            batch_size: 2,
            db_batch_size: 128,
            flush_interval: Duration::from_millis(10),
            workers: 1,
            db_write_concurrency_limit: None,
            full_policy: super::super::RequestCandidateQueueFullPolicy::Drop,
        },
    );

    runtime
        .enqueue_or_fallback(record("req", 0, 0, RequestCandidateStatus::Success))
        .await
        .unwrap();

    for _ in 0..50 {
        let rows = repository.list_by_request_id("req").await.unwrap();
        if rows.len() == 1 {
            assert_eq!(rows[0].status, RequestCandidateStatus::Success);
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    panic!("async request candidate queue did not flush record in time");
}

#[tokio::test]
async fn streaming_status_flushes_ahead_of_normal_backlog() {
    let repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let runtime = RequestCandidateQueueRuntime::spawn(
        repository.clone(),
        RequestCandidateQueueConfig {
            mode: super::super::RequestCandidateWriteMode::Async,
            capacity: 64,
            batch_size: 64,
            db_batch_size: 64,
            flush_interval: Duration::from_secs(5),
            workers: 1,
            db_write_concurrency_limit: None,
            full_policy: super::super::RequestCandidateQueueFullPolicy::Drop,
        },
    );

    runtime
        .enqueue_or_fallback(record(
            "priority-target",
            0,
            0,
            RequestCandidateStatus::Pending,
        ))
        .await
        .unwrap();
    for index in 0..32 {
        runtime
            .enqueue_or_fallback(record(
                &format!("normal-backlog-{index}"),
                0,
                0,
                RequestCandidateStatus::Available,
            ))
            .await
            .unwrap();
    }
    runtime
        .enqueue_or_fallback(record(
            "priority-target",
            0,
            0,
            RequestCandidateStatus::Streaming,
        ))
        .await
        .unwrap();

    let candidate = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let candidates = repository
                .list_by_request_id("priority-target")
                .await
                .unwrap();
            if let Some(candidate) = candidates
                .into_iter()
                .find(|candidate| candidate.status == RequestCandidateStatus::Streaming)
                .filter(|_| {
                    runtime
                        .metrics
                        .priority_flushed_total
                        .load(Ordering::Acquire)
                        >= 2
                })
            {
                break candidate;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("streaming status should bypass the normal persistence backlog");

    assert_eq!(candidate.status, RequestCandidateStatus::Streaming);
    assert_eq!(
        runtime
            .metrics
            .priority_flushed_total
            .load(Ordering::Acquire),
        2
    );
    assert!(runtime.metrics.pending_current.load(Ordering::Acquire) > 0);
}

#[tokio::test]
async fn active_lifecycle_bypasses_queued_terminal_backlog_after_current_write() {
    let repository = Arc::new(BlockingFirstBatchRequestCandidateRepository::default());
    let runtime = RequestCandidateQueueRuntime::spawn(
        repository.clone(),
        RequestCandidateQueueConfig {
            mode: super::super::RequestCandidateWriteMode::Async,
            capacity: 64,
            batch_size: 64,
            db_batch_size: 64,
            flush_interval: Duration::from_secs(5),
            workers: 1,
            db_write_concurrency_limit: None,
            full_policy: super::super::RequestCandidateQueueFullPolicy::Sync,
        },
    );

    runtime
        .try_enqueue_priority_status(record(
            "terminal-blocker",
            0,
            0,
            RequestCandidateStatus::Success,
        ))
        .expect("terminal blocker should enter the terminal lane");
    tokio::time::timeout(
        Duration::from_secs(1),
        repository.first_batch_started.notified(),
    )
    .await
    .expect("first terminal DB batch should start");

    for index in 0..8 {
        runtime
            .try_enqueue_priority_status(record(
                &format!("terminal-backlog-{index}"),
                0,
                0,
                RequestCandidateStatus::Success,
            ))
            .expect("terminal backlog should enter the terminal lane");
    }
    for status in [
        RequestCandidateStatus::Pending,
        RequestCandidateStatus::Streaming,
        RequestCandidateStatus::Success,
    ] {
        runtime
            .try_enqueue_priority_status(record("active-target", 0, 0, status))
            .expect("target lifecycle should enter its lane");
    }

    repository.release_first_batch.notify_one();
    tokio::time::timeout(Duration::from_secs(2), async {
        while runtime.metrics.pending_current.load(Ordering::Acquire) != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("split lifecycle lanes should fully drain");

    let batches = repository
        .batches
        .lock()
        .expect("batch recorder lock")
        .clone();
    let batch_index = |request_id: &str, status: RequestCandidateStatus| {
        batches
            .iter()
            .position(|batch| {
                batch.iter().any(|candidate| {
                    candidate.request_id == request_id && candidate.status == status
                })
            })
            .expect("expected lifecycle batch")
    };
    let pending_index = batch_index("active-target", RequestCandidateStatus::Pending);
    let streaming_index = batch_index("active-target", RequestCandidateStatus::Streaming);
    let terminal_index = batch_index("active-target", RequestCandidateStatus::Success);
    let backlog_index = batch_index("terminal-backlog-0", RequestCandidateStatus::Success);
    assert!(pending_index < streaming_index);
    assert!(streaming_index < terminal_index);
    assert!(streaming_index < backlog_index);
    assert_eq!(
        runtime
            .metrics
            .active_queued_current
            .load(Ordering::Acquire),
        0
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
            .terminal_queued_current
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
async fn bounded_priority_backpressure_preserves_fifo_order_while_db_is_blocked() {
    let repository = Arc::new(BlockingFirstBatchRequestCandidateRepository::default());
    let runtime = RequestCandidateQueueRuntime::spawn(
        repository.clone(),
        RequestCandidateQueueConfig {
            mode: super::super::RequestCandidateWriteMode::Async,
            capacity: 2,
            batch_size: 1,
            db_batch_size: 1,
            flush_interval: Duration::from_secs(5),
            workers: 1,
            db_write_concurrency_limit: None,
            full_policy: super::super::RequestCandidateQueueFullPolicy::Sync,
        },
    );

    runtime
        .enqueue_or_fallback(record(
            "priority-blocker",
            0,
            0,
            RequestCandidateStatus::Streaming,
        ))
        .await
        .unwrap();
    tokio::time::timeout(
        Duration::from_secs(1),
        repository.first_batch_started.notified(),
    )
    .await
    .expect("priority worker should start its first DB batch");
    runtime
        .try_enqueue_priority_status(record(
            "priority-order",
            0,
            0,
            RequestCandidateStatus::Pending,
        ))
        .expect("pending status should synchronously enter the priority lane");
    let overflow = runtime
        .try_enqueue_priority_status(record(
            "priority-order",
            0,
            0,
            RequestCandidateStatus::Streaming,
        ))
        .expect_err("full lifecycle admission should apply backpressure");
    let runtime_for_tail = Arc::clone(&runtime);
    let tail = tokio::spawn(async move {
        runtime_for_tail
            .enqueue_or_fallback(overflow)
            .await
            .expect("streaming status should wait for bounded admission");
        runtime_for_tail
            .enqueue_or_fallback(record(
                "priority-order",
                0,
                0,
                RequestCandidateStatus::Success,
            ))
            .await
            .expect("terminal status should retain FIFO order behind streaming");
    });
    tokio::task::yield_now().await;
    assert!(
        !tail.is_finished(),
        "overflow enqueue should be backpressured"
    );
    assert_eq!(
        runtime
            .metrics
            .active_queued_current
            .load(Ordering::Acquire),
        1
    );
    assert_eq!(
        runtime.metrics.priority_max_queued.load(Ordering::Acquire),
        1
    );
    assert_eq!(runtime.priority_admission.available_permits(), 0);
    assert!(
        runtime
            .metrics
            .priority_async_overflow_total
            .load(Ordering::Acquire)
            > 0
    );

    repository.release_first_batch.notify_one();
    tokio::time::timeout(Duration::from_secs(2), tail)
        .await
        .expect("bounded lifecycle tail should resume after DB progress")
        .expect("bounded lifecycle tail task should complete");
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if runtime.metrics.pending_current.load(Ordering::Acquire) == 0 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("ordered priority lane should drain after the first DB batch is released");

    let statuses = repository
        .batches
        .lock()
        .expect("batch recorder lock")
        .iter()
        .flatten()
        .filter(|candidate| candidate.request_id == "priority-order")
        .map(|candidate| candidate.status)
        .collect::<Vec<_>>();
    assert_eq!(
        statuses,
        vec![
            RequestCandidateStatus::Pending,
            RequestCandidateStatus::Streaming,
            RequestCandidateStatus::Success,
        ]
    );
    assert_eq!(
        runtime
            .metrics
            .active_queued_current
            .load(Ordering::Acquire),
        0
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
            .terminal_queued_current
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
    assert_eq!(runtime.priority_admission.available_permits(), 2);
}

#[tokio::test]
async fn sustained_db_failure_keeps_lifecycle_resident_set_bounded() {
    let repository = Arc::new(FailUntilReleasedRequestCandidateRepository::default());
    let runtime = RequestCandidateQueueRuntime::spawn(
        repository.clone(),
        RequestCandidateQueueConfig {
            mode: super::super::RequestCandidateWriteMode::Async,
            capacity: 2,
            batch_size: 1,
            db_batch_size: 1,
            flush_interval: Duration::from_millis(5),
            workers: 1,
            db_write_concurrency_limit: None,
            full_policy: super::super::RequestCandidateQueueFullPolicy::Drop,
        },
    );

    runtime
        .try_enqueue_priority_status(record(
            "outage-bounded-1",
            0,
            0,
            RequestCandidateStatus::Pending,
        ))
        .expect("first lifecycle record should enter admission");
    tokio::time::timeout(Duration::from_secs(1), repository.first_attempt.notified())
        .await
        .expect("worker should observe the injected DB failure");
    runtime
        .try_enqueue_priority_status(record(
            "outage-bounded-2",
            0,
            0,
            RequestCandidateStatus::Pending,
        ))
        .expect("second lifecycle record should fill admission");
    let overflow = runtime
        .try_enqueue_priority_status(record(
            "outage-bounded-3",
            0,
            0,
            RequestCandidateStatus::Pending,
        ))
        .expect_err("third lifecycle record must observe bounded admission");
    let runtime_for_overflow = Arc::clone(&runtime);
    let overflow_task = tokio::spawn(async move {
        runtime_for_overflow
            .enqueue_or_fallback(overflow)
            .await
            .expect("lossless lifecycle overflow should resume after DB recovery");
    });

    tokio::time::timeout(Duration::from_secs(1), async {
        while repository.attempts.load(Ordering::Acquire) < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("lifecycle retry should run after its backoff");
    assert!(!overflow_task.is_finished());
    assert_eq!(runtime.priority_admission.available_permits(), 0);
    assert_eq!(
        runtime
            .metrics
            .priority_pending_current
            .load(Ordering::Acquire),
        2
    );
    assert_eq!(
        runtime.metrics.enqueued_total.load(Ordering::Acquire),
        2,
        "sustained failures must not admit an unbounded retry resident set"
    );
    let attempts_during_outage = repository.attempts.load(Ordering::Acquire);
    assert!(attempts_during_outage >= 2);

    repository.failing.store(false, Ordering::Release);
    tokio::time::timeout(Duration::from_secs(2), overflow_task)
        .await
        .expect("overflow should resume after repository recovery")
        .expect("overflow task should complete");
    tokio::time::timeout(Duration::from_secs(2), async {
        while runtime.metrics.pending_current.load(Ordering::Acquire) != 0
            || runtime.priority_admission.available_permits() != 2
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("bounded lifecycle retries should fully drain after recovery");
    assert_eq!(runtime.priority_admission.available_permits(), 2);
    for request_id in ["outage-bounded-1", "outage-bounded-2", "outage-bounded-3"] {
        assert_eq!(
            repository
                .inner
                .list_by_request_id(request_id)
                .await
                .expect("recovered lifecycle record should be readable")
                .len(),
            1
        );
    }
}

#[tokio::test]
async fn sustained_db_failure_keeps_normal_resident_set_bounded() {
    let repository = Arc::new(FailUntilReleasedRequestCandidateRepository::default());
    let runtime = RequestCandidateQueueRuntime::spawn(
        repository.clone(),
        RequestCandidateQueueConfig {
            mode: super::super::RequestCandidateWriteMode::Async,
            capacity: 2,
            batch_size: 1,
            db_batch_size: 1,
            flush_interval: Duration::from_millis(5),
            workers: 1,
            db_write_concurrency_limit: None,
            full_policy: super::super::RequestCandidateQueueFullPolicy::Drop,
        },
    );

    runtime
        .enqueue_or_fallback(record(
            "normal-outage-bounded-1",
            0,
            0,
            RequestCandidateStatus::Available,
        ))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), repository.first_attempt.notified())
        .await
        .expect("worker should observe the injected normal-lane DB failure");
    runtime
        .enqueue_or_fallback(record(
            "normal-outage-bounded-2",
            0,
            0,
            RequestCandidateStatus::Available,
        ))
        .await
        .unwrap();
    runtime
        .enqueue_or_fallback(record(
            "normal-outage-dropped",
            0,
            0,
            RequestCandidateStatus::Available,
        ))
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(1), async {
        while repository.attempts.load(Ordering::Acquire) < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("normal retry should run after its backoff");
    assert_eq!(runtime.normal_admission.available_permits(), 0);
    assert_eq!(runtime.metrics.pending_current.load(Ordering::Acquire), 2);
    assert_eq!(runtime.metrics.enqueued_total.load(Ordering::Acquire), 2);
    assert_eq!(runtime.metrics.dropped_total.load(Ordering::Acquire), 1);
    let attempts_during_outage = repository.attempts.load(Ordering::Acquire);
    assert!(attempts_during_outage >= 2);

    repository.failing.store(false, Ordering::Release);
    tokio::time::timeout(Duration::from_secs(2), async {
        while runtime.metrics.pending_current.load(Ordering::Acquire) != 0
            || runtime.normal_admission.available_permits() != 2
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("bounded normal retries should fully drain after recovery");
    assert_eq!(runtime.normal_admission.available_permits(), 2);
    for request_id in ["normal-outage-bounded-1", "normal-outage-bounded-2"] {
        assert_eq!(
            repository
                .inner
                .list_by_request_id(request_id)
                .await
                .expect("recovered normal record should be readable")
                .len(),
            1
        );
    }
    assert!(repository
        .inner
        .list_by_request_id("normal-outage-dropped")
        .await
        .expect("dropped normal record lookup should succeed")
        .is_empty());
}
