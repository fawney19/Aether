use super::*;

#[tokio::test]
async fn active_micro_batch_collects_events_arriving_within_one_ms() {
    let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
    let metrics = RequestCandidateQueueMetrics::default();
    metrics.queued_current.store(1, Ordering::Release);
    metrics.priority_queued_current.store(1, Ordering::Release);
    metrics.active_queued_current.store(1, Ordering::Release);
    let first = record("micro-batch", 0, 0, RequestCandidateStatus::Streaming);
    let second = record("micro-batch", 1, 0, RequestCandidateStatus::Pending);
    // Seed the channel before starting the bounded receive window. Using
    // a scheduler yield here makes the test occasionally miss a sender
    // that did not run until after the intentionally tiny 1ms deadline.
    sender
        .send(RequestCandidateActiveQueueMessage::Record(second))
        .await
        .expect("micro-batch receiver open");
    let mut batch = vec![first];
    let mut barriers = Vec::new();
    let mut receiver_open = true;
    collect_active_micro_batch(
        &mut receiver,
        &mut batch,
        &mut barriers,
        4,
        &metrics,
        &mut receiver_open,
    )
    .await;

    assert_eq!(batch.len(), 2);
    assert!(barriers.is_empty());
    assert_eq!(metrics.queued_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.priority_queued_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.active_queued_current.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn sustained_priority_batches_give_ready_normal_records_a_turn() {
    let recorder = Arc::new(RecordingBatchRequestCandidateRepository::default());
    let repository: Arc<dyn RequestCandidateWriteRepository> = recorder.clone();
    let config = RequestCandidateQueueConfig {
        capacity: 16,
        batch_size: 1,
        db_batch_size: 1,
        flush_interval: Duration::from_secs(5),
        workers: 1,
        ..RequestCandidateQueueConfig::default()
    };
    let metrics = Arc::new(RequestCandidateQueueMetrics::default());
    let normal_admission = Arc::new(Semaphore::new(0));
    let priority_admission = Arc::new(Semaphore::new(0));
    let (normal_sender, normal_receiver) = tokio::sync::mpsc::channel(1);
    let (active_sender, active_receiver) = tokio::sync::mpsc::channel(16);
    let (terminal_sender, terminal_receiver) = tokio::sync::mpsc::channel(16);

    normal_sender
        .send(record(
            "normal-fairness",
            0,
            0,
            RequestCandidateStatus::Available,
        ))
        .await
        .expect("normal receiver open");
    for index in 0..(MAX_CONSECUTIVE_PRIORITY_FLUSHES * 2) {
        active_sender
            .send(RequestCandidateActiveQueueMessage::Record(record(
                &format!("priority-fairness-{index}"),
                0,
                0,
                RequestCandidateStatus::Streaming,
            )))
            .await
            .expect("priority receiver open");
    }
    drop(normal_sender);
    drop(active_sender);
    drop(terminal_sender);

    let priority_count = MAX_CONSECUTIVE_PRIORITY_FLUSHES * 2;
    metrics
        .queued_current
        .store(priority_count + 1, Ordering::Release);
    metrics
        .pending_current
        .store(priority_count + 1, Ordering::Release);
    metrics
        .priority_queued_current
        .store(priority_count, Ordering::Release);
    metrics
        .priority_pending_current
        .store(priority_count, Ordering::Release);
    metrics
        .active_queued_current
        .store(priority_count, Ordering::Release);
    metrics
        .active_pending_current
        .store(priority_count, Ordering::Release);

    run_worker(
        repository,
        config,
        Arc::clone(&metrics),
        None,
        0,
        normal_receiver,
        active_receiver,
        terminal_receiver,
        normal_admission,
        priority_admission,
    )
    .await;

    let batches = recorder.batches();
    let normal_batch_index = batches
        .iter()
        .position(|batch| {
            batch
                .iter()
                .any(|candidate| candidate.request_id == "normal-fairness")
        })
        .expect("normal record should be flushed");
    assert!(normal_batch_index <= MAX_CONSECUTIVE_PRIORITY_FLUSHES);
    assert_eq!(metrics.pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.priority_pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.active_pending_current.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn sustained_active_batches_give_ready_terminal_records_a_turn() {
    let recorder = Arc::new(RecordingBatchRequestCandidateRepository::default());
    let repository: Arc<dyn RequestCandidateWriteRepository> = recorder.clone();
    let config = RequestCandidateQueueConfig {
        capacity: 16,
        batch_size: 1,
        db_batch_size: 1,
        flush_interval: Duration::from_secs(5),
        workers: 1,
        ..RequestCandidateQueueConfig::default()
    };
    let metrics = Arc::new(RequestCandidateQueueMetrics::default());
    let normal_admission = Arc::new(Semaphore::new(0));
    let priority_admission = Arc::new(Semaphore::new(0));
    let (normal_sender, normal_receiver) = tokio::sync::mpsc::channel(1);
    let (active_sender, active_receiver) = tokio::sync::mpsc::channel(16);
    let (terminal_sender, terminal_receiver) = tokio::sync::mpsc::channel(16);
    let active_count = MAX_CONSECUTIVE_ACTIVE_FLUSHES * 3;
    for index in 0..active_count {
        active_sender
            .send(RequestCandidateActiveQueueMessage::Record(record(
                &format!("active-fairness-{index}"),
                0,
                0,
                RequestCandidateStatus::Streaming,
            )))
            .await
            .expect("active receiver open");
    }
    let barrier = Arc::new(RequestCandidateTerminalBarrier::new());
    barrier.ready.store(true, Ordering::Release);
    terminal_sender
        .send(RequestCandidateTerminalQueueRecord {
            record: record("terminal-fairness", 0, 0, RequestCandidateStatus::Success),
            barrier,
        })
        .await
        .expect("terminal receiver open");
    drop(normal_sender);
    drop(active_sender);
    drop(terminal_sender);

    let priority_count = active_count + 1;
    metrics
        .queued_current
        .store(priority_count, Ordering::Release);
    metrics
        .pending_current
        .store(priority_count, Ordering::Release);
    metrics
        .priority_queued_current
        .store(priority_count, Ordering::Release);
    metrics
        .priority_pending_current
        .store(priority_count, Ordering::Release);
    metrics
        .active_queued_current
        .store(active_count, Ordering::Release);
    metrics
        .active_pending_current
        .store(active_count, Ordering::Release);
    metrics.terminal_queued_current.store(1, Ordering::Release);
    metrics.terminal_pending_current.store(1, Ordering::Release);

    run_worker(
        repository,
        config,
        Arc::clone(&metrics),
        None,
        0,
        normal_receiver,
        active_receiver,
        terminal_receiver,
        normal_admission,
        priority_admission,
    )
    .await;

    let batches = recorder.batches();
    let terminal_batch_index = batches
        .iter()
        .position(|batch| {
            batch
                .iter()
                .any(|candidate| candidate.request_id == "terminal-fairness")
        })
        .expect("terminal record should be flushed");
    assert!(terminal_batch_index <= MAX_CONSECUTIVE_ACTIVE_FLUSHES);
    assert_eq!(metrics.pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.priority_pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.active_pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.terminal_pending_current.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn sustained_barrier_stream_gives_ready_terminal_records_a_turn() {
    let recorder = Arc::new(RecordingBatchRequestCandidateRepository::default());
    let repository: Arc<dyn RequestCandidateWriteRepository> = recorder.clone();
    let config = RequestCandidateQueueConfig {
        capacity: 32,
        batch_size: 1,
        db_batch_size: 1,
        flush_interval: Duration::from_secs(5),
        workers: 1,
        ..RequestCandidateQueueConfig::default()
    };
    let metrics = Arc::new(RequestCandidateQueueMetrics::default());
    let normal_admission = Arc::new(Semaphore::new(0));
    let priority_admission = Arc::new(Semaphore::new(0));
    let (normal_sender, normal_receiver) = tokio::sync::mpsc::channel(1);
    let (active_sender, active_receiver) = tokio::sync::mpsc::channel(32);
    let (terminal_sender, terminal_receiver) = tokio::sync::mpsc::channel(1);
    drop(normal_sender);

    let terminal_barrier = Arc::new(RequestCandidateTerminalBarrier::new());
    terminal_barrier.ready.store(true, Ordering::Release);
    terminal_sender
        .send(RequestCandidateTerminalQueueRecord {
            record: record(
                "terminal-amid-barriers",
                0,
                0,
                RequestCandidateStatus::Success,
            ),
            barrier: terminal_barrier,
        })
        .await
        .expect("terminal receiver open");
    drop(terminal_sender);
    metrics.queued_current.store(1, Ordering::Release);
    metrics.pending_current.store(1, Ordering::Release);
    metrics.priority_queued_current.store(1, Ordering::Release);
    metrics.priority_pending_current.store(1, Ordering::Release);
    metrics.terminal_queued_current.store(1, Ordering::Release);
    metrics.terminal_pending_current.store(1, Ordering::Release);

    for _ in 0..32 {
        let barrier = Arc::new(RequestCandidateTerminalBarrier::new());
        barrier.ready.store(true, Ordering::Release);
        active_sender
            .send(RequestCandidateActiveQueueMessage::Barrier(barrier))
            .await
            .expect("active receiver open");
    }
    let keep_producing = Arc::new(AtomicBool::new(true));
    let keep_producing_for_task = Arc::clone(&keep_producing);
    let producer = tokio::spawn(async move {
        while keep_producing_for_task.load(Ordering::Acquire) {
            let barrier = Arc::new(RequestCandidateTerminalBarrier::new());
            barrier.ready.store(true, Ordering::Release);
            if active_sender
                .send(RequestCandidateActiveQueueMessage::Barrier(barrier))
                .await
                .is_err()
            {
                break;
            }
        }
    });

    let worker = tokio::spawn(run_worker(
        repository,
        config,
        Arc::clone(&metrics),
        None,
        0,
        normal_receiver,
        active_receiver,
        terminal_receiver,
        normal_admission,
        priority_admission,
    ));
    let terminal_flushed = tokio::time::timeout(Duration::from_millis(500), async {
        loop {
            if recorder.batches().iter().any(|batch| {
                batch
                    .iter()
                    .any(|record| record.request_id == "terminal-amid-barriers")
            }) {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .is_ok();

    keep_producing.store(false, Ordering::Release);
    producer.abort();
    let _ = producer.await;
    tokio::time::timeout(Duration::from_secs(1), worker)
        .await
        .expect("worker should stop after the barrier producer closes")
        .expect("barrier fairness worker should complete");
    assert!(
        terminal_flushed,
        "continuous barrier traffic must not starve a ready terminal record"
    );
    assert_eq!(metrics.pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.terminal_pending_current.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn released_terminal_front_flushes_without_waiting_for_ticker() {
    let recorder = Arc::new(BlockingFirstBatchRequestCandidateRepository::default());
    let repository: Arc<dyn RequestCandidateWriteRepository> = recorder.clone();
    let config = RequestCandidateQueueConfig {
        capacity: 2,
        batch_size: 1,
        db_batch_size: 1,
        flush_interval: Duration::from_secs(5),
        workers: 1,
        ..RequestCandidateQueueConfig::default()
    };
    let metrics = Arc::new(RequestCandidateQueueMetrics::default());
    let normal_admission = Arc::new(Semaphore::new(0));
    let priority_admission = Arc::new(Semaphore::new(0));
    let (normal_sender, normal_receiver) = tokio::sync::mpsc::channel(1);
    let (active_sender, active_receiver) = tokio::sync::mpsc::channel(2);
    let (terminal_sender, terminal_receiver) = tokio::sync::mpsc::channel(2);
    let barrier = Arc::new(RequestCandidateTerminalBarrier::new());

    terminal_sender
        .send(RequestCandidateTerminalQueueRecord {
            record: record(
                "terminal-after-barrier",
                0,
                0,
                RequestCandidateStatus::Success,
            ),
            barrier: Arc::clone(&barrier),
        })
        .await
        .expect("terminal receiver open");
    normal_sender
        .send(record(
            "normal-wakeup-sentinel",
            0,
            0,
            RequestCandidateStatus::Available,
        ))
        .await
        .expect("normal receiver open");

    metrics.queued_current.store(2, Ordering::Release);
    metrics.pending_current.store(2, Ordering::Release);
    metrics.priority_queued_current.store(1, Ordering::Release);
    metrics.priority_pending_current.store(1, Ordering::Release);
    metrics.terminal_queued_current.store(1, Ordering::Release);
    metrics.terminal_pending_current.store(1, Ordering::Release);
    metrics.terminal_barrier_pending.store(1, Ordering::Release);

    let worker_metrics = Arc::clone(&metrics);
    let worker = tokio::spawn(async move {
        run_worker(
            repository,
            config,
            worker_metrics,
            None,
            0,
            normal_receiver,
            active_receiver,
            terminal_receiver,
            normal_admission,
            priority_admission,
        )
        .await;
    });

    tokio::time::timeout(
        Duration::from_secs(1),
        recorder.first_batch_started.notified(),
    )
    .await
    .expect("normal sentinel should start after terminal is parked at the front");
    recorder.release_first_batch.notify_one();
    active_sender
        .send(RequestCandidateActiveQueueMessage::Barrier(barrier))
        .await
        .expect("active receiver open");
    drop(normal_sender);
    drop(active_sender);
    drop(terminal_sender);

    tokio::time::timeout(Duration::from_millis(500), worker)
        .await
        .expect("released terminal front must not wait for the five-second ticker")
        .expect("candidate worker should finish");

    let batches = recorder
        .batches
        .lock()
        .expect("batch recorder lock")
        .clone();
    assert_eq!(batches.len(), 2);
    assert_eq!(batches[0][0].request_id, "normal-wakeup-sentinel");
    assert_eq!(batches[1][0].request_id, "terminal-after-barrier");
    assert_eq!(metrics.pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.terminal_pending_current.load(Ordering::Acquire), 0);
    assert_eq!(metrics.terminal_barrier_pending.load(Ordering::Acquire), 0);
}
