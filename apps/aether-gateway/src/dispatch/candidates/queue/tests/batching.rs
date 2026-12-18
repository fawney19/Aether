use super::*;

#[tokio::test]
async fn async_queue_flushes_records_with_batch_repository_call() {
    let repository = Arc::new(CountingBatchRequestCandidateRepository::default());
    let runtime = RequestCandidateQueueRuntime::spawn(
        repository.clone(),
        RequestCandidateQueueConfig {
            mode: super::super::RequestCandidateWriteMode::Async,
            capacity: 16,
            batch_size: 4,
            db_batch_size: 128,
            flush_interval: Duration::from_millis(100),
            workers: 1,
            db_write_concurrency_limit: None,
            full_policy: super::super::RequestCandidateQueueFullPolicy::Drop,
        },
    );

    for index in 0..4 {
        runtime
            .enqueue_or_fallback(record(
                "req-batch",
                index,
                0,
                RequestCandidateStatus::Success,
            ))
            .await
            .unwrap();
    }

    for _ in 0..50 {
        if runtime.metrics.pending_current.load(Ordering::Acquire) == 0 {
            assert_eq!(repository.upsert_many_calls.load(Ordering::Acquire), 1);
            assert_eq!(repository.upsert_calls.load(Ordering::Acquire), 0);
            assert_eq!(
                runtime.metrics.flush_sql_ops_total.load(Ordering::Acquire),
                1
            );
            assert_eq!(
                runtime
                    .metrics
                    .flush_sql_records_total
                    .load(Ordering::Acquire),
                4
            );
            assert_eq!(
                runtime
                    .metrics
                    .db_write_max_in_flight
                    .load(Ordering::Acquire),
                1
            );
            assert_eq!(
                runtime.metrics.db_write_in_flight.load(Ordering::Acquire),
                0
            );
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    panic!("async request candidate queue did not finish batch flush in time");
}

#[tokio::test]
async fn async_queue_splits_compacted_flush_into_db_batches() {
    let repository = Arc::new(CountingBatchRequestCandidateRepository::default());
    let runtime = RequestCandidateQueueRuntime::spawn(
        repository.clone(),
        RequestCandidateQueueConfig {
            mode: super::super::RequestCandidateWriteMode::Async,
            capacity: 16,
            batch_size: 5,
            db_batch_size: 2,
            flush_interval: Duration::from_millis(100),
            workers: 1,
            db_write_concurrency_limit: None,
            full_policy: super::super::RequestCandidateQueueFullPolicy::Drop,
        },
    );

    for index in 0..5 {
        runtime
            .enqueue_or_fallback(record(
                "req-db-batch",
                index,
                0,
                RequestCandidateStatus::Success,
            ))
            .await
            .unwrap();
    }

    for _ in 0..50 {
        if runtime.metrics.pending_current.load(Ordering::Acquire) == 0 {
            assert_eq!(repository.upsert_many_calls.load(Ordering::Acquire), 3);
            assert_eq!(
                runtime.metrics.flush_batches_total.load(Ordering::Acquire),
                1
            );
            assert_eq!(
                runtime.metrics.flush_sql_ops_total.load(Ordering::Acquire),
                3
            );
            assert_eq!(
                runtime
                    .metrics
                    .flush_sql_records_total
                    .load(Ordering::Acquire),
                5
            );
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    panic!("async request candidate queue did not split DB batches in time");
}

#[tokio::test]
async fn async_queue_db_write_gate_limits_concurrent_batch_writes() {
    let repository = Arc::new(CountingBatchRequestCandidateRepository::default());
    let runtime = RequestCandidateQueueRuntime::spawn(
        repository.clone(),
        RequestCandidateQueueConfig {
            mode: super::super::RequestCandidateWriteMode::Async,
            capacity: 64,
            batch_size: 1,
            db_batch_size: 128,
            flush_interval: Duration::from_millis(100),
            workers: 4,
            db_write_concurrency_limit: Some(2),
            full_policy: super::super::RequestCandidateQueueFullPolicy::Drop,
        },
    );

    for index in 0..8 {
        runtime
            .enqueue_or_fallback(record(
                &format!("req-gate-{index}"),
                0,
                0,
                RequestCandidateStatus::Success,
            ))
            .await
            .unwrap();
    }

    for _ in 0..100 {
        if runtime.metrics.pending_current.load(Ordering::Acquire) == 0 {
            assert_eq!(repository.max_active_upsert_many.load(Ordering::Acquire), 2);
            assert_eq!(
                runtime
                    .metrics
                    .db_write_max_in_flight
                    .load(Ordering::Acquire),
                2
            );
            assert!(runtime.metrics.db_write_wait_total.load(Ordering::Acquire) > 0);
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    panic!("async request candidate queue did not finish gated writes in time");
}

#[tokio::test]
async fn async_queue_preserves_same_slot_order_with_multiple_workers() {
    let repository = Arc::new(DelayedPendingRequestCandidateRepository::default());
    let runtime = RequestCandidateQueueRuntime::spawn(
        repository.clone(),
        RequestCandidateQueueConfig {
            mode: super::super::RequestCandidateWriteMode::Async,
            capacity: 16,
            batch_size: 1,
            db_batch_size: 128,
            flush_interval: Duration::from_millis(100),
            workers: 2,
            db_write_concurrency_limit: None,
            full_policy: super::super::RequestCandidateQueueFullPolicy::Drop,
        },
    );

    runtime
        .enqueue_or_fallback(record("req-order", 0, 0, RequestCandidateStatus::Pending))
        .await
        .unwrap();
    runtime
        .enqueue_or_fallback(record("req-order", 0, 0, RequestCandidateStatus::Success))
        .await
        .unwrap();

    for _ in 0..50 {
        if runtime.metrics.pending_current.load(Ordering::Acquire) == 0 {
            let rows = repository
                .inner
                .list_by_request_id("req-order")
                .await
                .unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].status, RequestCandidateStatus::Success);
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    panic!("async request candidate queue did not finish ordered same-slot writes in time");
}
