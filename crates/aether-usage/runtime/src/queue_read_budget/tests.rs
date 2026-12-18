use std::collections::BTreeMap;
use std::future::Future;
use std::task::Poll;

use super::*;

#[tokio::test]
async fn queue_read_budget_cancelled_wait_preserves_current_reservations() {
    let budget = Arc::new(QueueReadBudget::new(32, 16));
    let (_, first) = budget.reserve(8, 8).await.unwrap();
    let (_, second) = budget.reserve(8, 8).await.unwrap();
    let mut pending = Box::pin(budget.reserve(1, 8));
    std::future::poll_fn(|cx| {
        assert!(pending.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    assert_eq!(budget.snapshot().reserved_bytes, 32);
    assert_eq!(budget.snapshot().waiters, 1);
    drop(pending);
    assert_eq!(budget.snapshot().waiters, 0);
    assert_eq!(budget.snapshot().wait_total, 1);
    drop(first);
    let (_, replacement) = budget.reserve(2, 8).await.unwrap();
    assert_eq!(budget.snapshot().reserved_bytes, 32);
    drop((second, replacement));
    assert_eq!(budget.snapshot().reserved_bytes, 0);
    assert_eq!(budget.permits.available_permits(), 32);
}

#[tokio::test]
async fn queue_read_budget_counts_payload_values_and_observes_legacy_excess_without_waiting() {
    let budget = Arc::new(QueueReadBudget::new(16, 16));
    let (count, mut reservation) = budget.reserve(2, 8).await.unwrap();
    assert_eq!(count, 2);
    let entries = [RuntimeQueueEntry {
        id: "1-0".to_string(),
        fields: BTreeMap::from([("payload".to_string(), "x".repeat(8))]),
    }];
    reservation.observe_entries(&entries, 8);
    assert_eq!(budget.snapshot().reserved_bytes, 8);
    assert_eq!(budget.snapshot().actual_field_bytes_total, 15);
    assert_eq!(budget.snapshot().oversized_entries_total, 0);
    let (_, mut legacy) = budget.reserve(1, 8).await.unwrap();
    let legacy_entries = [RuntimeQueueEntry {
        id: "2-0".to_string(),
        fields: BTreeMap::from([
            ("payload".to_string(), "x".repeat(8)),
            ("extra".to_string(), "y".repeat(24)),
        ]),
    }];
    legacy.observe_entries(&legacy_entries, 8);
    assert_eq!(budget.snapshot().reserved_bytes, 16);
    assert_eq!(budget.snapshot().actual_field_bytes_total, 59);
    assert_eq!(budget.snapshot().oversized_entries_total, 1);
    assert_eq!(budget.snapshot().oversized_batches_total, 1);
    assert_eq!(budget.snapshot().wait_total, 0);
    drop((reservation, legacy));
    assert_eq!(budget.snapshot().reserved_bytes, 0);
}

#[tokio::test]
async fn queue_read_budget_empty_response_releases_all_reserved_bytes() {
    let budget = Arc::new(QueueReadBudget::new(16, 16));
    let (_, mut reservation) = budget.reserve(2, 8).await.unwrap();
    reservation.observe_entries(&[], 8);
    assert_eq!(budget.snapshot().reserved_bytes, 0);
    assert_eq!(budget.permits.available_permits(), 16);
    drop(reservation);
    assert_eq!(budget.snapshot().reserved_bytes, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queue_read_budget_concurrent_shrink_and_drop_preserve_shared_capacity() {
    let budget = Arc::new(QueueReadBudget::new(64, 16));
    let barrier = Arc::new(tokio::sync::Barrier::new(16));
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..16 {
        let budget = Arc::clone(&budget);
        let barrier = Arc::clone(&barrier);
        tasks.spawn(async move {
            barrier.wait().await;
            for _ in 0..16 {
                let (count, mut reservation) = budget.reserve(128, 8).await.unwrap();
                assert_eq!(count, 2);
                assert!(budget.snapshot().reserved_bytes <= 64);
                reservation.observe_entries(
                    &[RuntimeQueueEntry {
                        id: "1-0".to_string(),
                        fields: BTreeMap::from([("payload".to_string(), "12345678".to_string())]),
                    }],
                    8,
                );
                tokio::task::yield_now().await;
                drop(reservation);
            }
        });
    }
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while let Some(result) = tasks.join_next().await {
            result.expect("reservation task");
        }
    })
    .await
    .expect("all shared reservations complete");
    assert_eq!(budget.snapshot().reserved_bytes, 0);
    assert_eq!(budget.snapshot().waiters, 0);
    assert_eq!(budget.snapshot().actual_field_bytes_total, 16 * 16 * 15);
    assert_eq!(budget.permits.available_permits(), 64);
}

#[tokio::test]
async fn queue_read_budget_large_values_cannot_overflow_or_wait_for_impossible_permits() {
    let budget = Arc::new(QueueReadBudget::new(usize::MAX, usize::MAX));
    let maximum = maximum_budget_bytes();
    assert_eq!(budget.snapshot().limit_bytes, maximum);
    let (count, reservation) = budget.reserve(usize::MAX, 1).await.unwrap();
    assert_eq!(count, maximum);
    assert_eq!(budget.snapshot().reserved_bytes, maximum);
    drop(reservation);
    assert!(matches!(
        budget.reserve(1, maximum + 1).await,
        Err(DataLayerError::InvalidConfiguration(_))
    ));
    assert!(matches!(
        budget.reserve(1, 0).await,
        Err(DataLayerError::InvalidConfiguration(_))
    ));
    let small_batch = Arc::new(QueueReadBudget::new(32, 4));
    let (count, reservation) = small_batch.reserve(usize::MAX, 16).await.unwrap();
    assert_eq!(count, 1);
    assert_eq!(small_batch.snapshot().reserved_bytes, 16);
    drop(reservation);
}

#[test]
fn queue_read_budget_env_uses_positive_defaults_and_caps_extreme_values() {
    for raw in [None, Some(""), Some("0"), Some("-1"), Some("bad")] {
        assert_eq!(configured_bytes(raw, 128), 128);
    }
    assert_eq!(configured_bytes(Some(" 42 "), 128), 42);
    assert_eq!(
        configured_bytes(Some(&u128::MAX.to_string()), 128),
        maximum_budget_bytes()
    );
}
