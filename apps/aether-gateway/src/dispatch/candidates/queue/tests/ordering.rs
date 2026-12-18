use super::*;

#[tokio::test]
async fn flush_commits_pending_streaming_and_terminal_in_distinct_batches() {
    let recorder = Arc::new(RecordingBatchRequestCandidateRepository::default());
    let repository: Arc<dyn RequestCandidateWriteRepository> = recorder.clone();
    let config = RequestCandidateQueueConfig {
        db_batch_size: 512,
        ..RequestCandidateQueueConfig::default()
    };
    let metrics = RequestCandidateQueueMetrics::default();
    metrics.pending_current.store(6, Ordering::Release);
    metrics.priority_pending_current.store(6, Ordering::Release);
    let mut batch = vec![
        record("ordered", 0, 0, RequestCandidateStatus::Pending),
        record("ordered", 0, 0, RequestCandidateStatus::Streaming),
        record("ordered", 0, 0, RequestCandidateStatus::Success),
        record("ordered", 1, 0, RequestCandidateStatus::Pending),
        record("ordered", 1, 0, RequestCandidateStatus::Streaming),
        record("ordered", 1, 0, RequestCandidateStatus::Failed),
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

    let batches = recorder.batches();
    assert_eq!(batches.len(), 3);
    assert!(batches[0]
        .iter()
        .all(|candidate| candidate.status == RequestCandidateStatus::Pending));
    assert!(batches[1]
        .iter()
        .all(|candidate| candidate.status == RequestCandidateStatus::Streaming));
    assert!(batches[2].iter().all(|candidate| {
        super::super::compaction::request_candidate_status_is_terminal(candidate.status)
    }));
    assert!(batches
        .iter()
        .all(|batch| super::super::compaction::request_candidate_slots_are_unique(batch)));
    assert!(batch.is_empty());
    assert_eq!(metrics.pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.priority_pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.flushed_total.load(Ordering::Acquire), 6);
    assert_eq!(metrics.priority_flushed_total.load(Ordering::Acquire), 6);
    assert_eq!(metrics.flush_sql_ops_total.load(Ordering::Acquire), 3);
}

#[tokio::test]
async fn pending_is_visible_before_streaming_batch_starts() {
    let recorder = Arc::new(BlockingStreamingBatchRequestCandidateRepository::default());
    let repository: Arc<dyn RequestCandidateWriteRepository> = recorder.clone();
    let config = RequestCandidateQueueConfig {
        db_batch_size: 512,
        ..RequestCandidateQueueConfig::default()
    };
    let metrics = Arc::new(RequestCandidateQueueMetrics::default());
    metrics.pending_current.store(3, Ordering::Release);
    metrics.priority_pending_current.store(3, Ordering::Release);
    let worker_metrics = Arc::clone(&metrics);
    let worker_config = config.clone();
    let worker_repository = Arc::clone(&repository);
    let worker = tokio::spawn(async move {
        let mut batch = vec![
            record("visible", 0, 0, RequestCandidateStatus::Pending),
            record("visible", 0, 0, RequestCandidateStatus::Streaming),
            record("visible", 0, 0, RequestCandidateStatus::Success),
        ];
        flush_batch(
            &worker_repository,
            &worker_config,
            &worker_metrics,
            None,
            0,
            RequestCandidateQueueLane::Active,
            &mut batch,
            None,
        )
        .await;
    });

    tokio::time::timeout(
        Duration::from_secs(1),
        recorder.streaming_batch_started.notified(),
    )
    .await
    .expect("streaming stage should start after pending commit");
    let pending = recorder
        .inner
        .list_by_request_id("visible")
        .await
        .expect("pending candidate should be readable");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].status, RequestCandidateStatus::Pending);

    recorder.release_streaming_batch.notify_one();
    worker.await.expect("lifecycle flush should complete");
    let final_candidate = recorder
        .inner
        .list_by_request_id("visible")
        .await
        .expect("final candidate should be readable");
    assert_eq!(final_candidate[0].status, RequestCandidateStatus::Success);
    assert_eq!(metrics.pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.priority_pending_current.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn terminal_lane_preserves_fifo_last_write_wins_for_same_slot() {
    let repository = Arc::new(RecordingBatchRequestCandidateRepository::default());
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
        RequestCandidateStatus::Failed,
        RequestCandidateStatus::Success,
    ] {
        runtime
            .try_enqueue_priority_status(record("terminal-last-write", 0, 0, status))
            .expect("lifecycle status should enter its split lane");
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while runtime.metrics.pending_current.load(Ordering::Acquire) != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("terminal last-write lifecycle should drain");

    let stored = repository
        .inner
        .list_by_request_id("terminal-last-write")
        .await
        .expect("terminal last-write candidate should be readable");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].status, RequestCandidateStatus::Success);
    let terminal_statuses = repository
        .batches()
        .into_iter()
        .flatten()
        .filter(|candidate| {
            super::super::compaction::request_candidate_status_is_terminal(candidate.status)
        })
        .map(|candidate| candidate.status)
        .collect::<Vec<_>>();
    assert_eq!(terminal_statuses, vec![RequestCandidateStatus::Success]);
    assert_eq!(runtime.metrics.compacted_total.load(Ordering::Acquire), 1);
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
async fn closed_priority_fast_path_falls_back_without_terminal_regression() {
    let repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let (normal_sender, normal_receiver) = tokio::sync::mpsc::channel(1);
    let (active_sender, active_receiver) = tokio::sync::mpsc::channel(1);
    let (terminal_sender, terminal_receiver) = tokio::sync::mpsc::channel(1);
    drop(normal_receiver);
    drop(active_receiver);
    drop(terminal_receiver);
    let metrics = Arc::new(RequestCandidateQueueMetrics::default());
    let runtime = RequestCandidateQueueRuntime {
        senders: vec![normal_sender],
        active_senders: vec![active_sender],
        terminal_senders: vec![terminal_sender],
        normal_admission: Arc::new(Semaphore::new(1)),
        priority_admission: Arc::new(Semaphore::new(1)),
        priority_capacity: 1,
        repository: repository.clone(),
        config: RequestCandidateQueueConfig {
            mode: super::super::RequestCandidateWriteMode::Async,
            capacity: 1,
            batch_size: 1,
            db_batch_size: 1,
            flush_interval: Duration::from_secs(1),
            workers: 1,
            db_write_concurrency_limit: None,
            full_policy: super::super::RequestCandidateQueueFullPolicy::Sync,
        },
        metrics: Arc::clone(&metrics),
        db_write_gate: None,
    };

    for status in [
        RequestCandidateStatus::Pending,
        RequestCandidateStatus::Streaming,
        RequestCandidateStatus::Success,
        RequestCandidateStatus::Streaming,
    ] {
        let fallback = runtime
            .try_enqueue_priority_status(record("closed-priority-fallback", 0, 0, status))
            .expect_err("closed priority lane must return the unpersisted record");
        assert_eq!(fallback.status, status);
        runtime.enqueue_or_fallback(fallback).await.unwrap();
    }

    let rows = repository
        .list_by_request_id("closed-priority-fallback")
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, RequestCandidateStatus::Success);
    assert_eq!(metrics.queued_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.priority_queued_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.priority_pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.active_queued_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.active_pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.terminal_queued_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.terminal_pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.terminal_barrier_pending.load(Ordering::Acquire), 0);
    assert_eq!(metrics.sync_fallback_total.load(Ordering::Acquire), 4);
}
