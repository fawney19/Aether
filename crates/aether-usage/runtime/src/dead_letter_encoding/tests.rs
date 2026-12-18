use std::time::Duration;

use super::*;

fn test_entry() -> RuntimeQueueEntry {
    RuntimeQueueEntry {
        id: "10-3".to_string(),
        fields: BTreeMap::from([
            ("payload".to_string(), "historical payload".to_string()),
            ("extra".to_string(), "original metadata".to_string()),
        ]),
    }
}

#[tokio::test]
async fn dead_letter_encoding_preserves_complete_wire_and_all_escape_forms() {
    let control_bytes = (0u8..=31).map(char::from).collect::<String>();
    let mut entry = test_entry();
    entry.id.push_str("\"\\\n");
    entry.fields.insert(
        format!("{control_bytes}\"\\"),
        format!("{control_bytes}\"\\\u{4e2d}\u{6587}\u{1f600}"),
    );
    let error = format!("error:{control_bytes}\"\\\u{00e9}");
    let expected = serde_json::to_string(&DeadLetterPayload {
        entry_id: &entry.id,
        fields: &entry.fields,
        error: &error,
    })
    .unwrap();
    let size = encoding_size(&entry, &error).unwrap();
    assert!(expected.len() <= size.json);
    let budget = Arc::new(DeadLetterEncodingBudget::new(size.total, 1));
    let encoded = budget
        .try_reserve(&entry, &error)
        .unwrap()
        .encode_owned(entry.clone(), error.clone())
        .await
        .unwrap();
    assert_eq!(encoded.entry_id, entry.id);
    assert_eq!(encoded.fields.len(), 1);
    assert_eq!(encoded.fields["payload"], expected);
    let decoded: serde_json::Value = serde_json::from_str(&encoded.fields["payload"]).unwrap();
    assert_eq!(
        decoded["fields"],
        serde_json::to_value(entry.fields).unwrap()
    );
    assert_eq!(decoded["error"], error);
    assert_eq!(budget.snapshot().encoded_total, 1);
    assert_eq!(budget.snapshot().reserved_bytes, size.total);
    assert_eq!(budget.snapshot().active_jobs, 1);
    drop(encoded);
    assert_eq!(budget.snapshot().reserved_bytes, 0);
    assert_eq!(budget.snapshot().active_jobs, 0);
}

#[test]
fn dead_letter_encoding_budget_rejects_oversize_and_saturation_without_waiters() {
    let entry = test_entry();
    let size = encoding_size(&entry, "failure").unwrap();
    let too_small = Arc::new(DeadLetterEncodingBudget::new(size.total - 1, 1));
    assert!(matches!(
        too_small.try_reserve(&entry, "failure"),
        Err(DataLayerError::InvalidInput(_))
    ));
    assert_eq!(too_small.snapshot().oversized_rejected_total, 1);
    assert_eq!(too_small.snapshot().reserved_bytes, 0);
    assert_eq!(too_small.snapshot().active_jobs, 0);

    for (limit, jobs) in [(size.total, 2), (size.total * 2, 1)] {
        let budget = Arc::new(DeadLetterEncodingBudget::new(limit, jobs));
        let first = budget.try_reserve(&entry, "failure").unwrap();
        assert!(matches!(
            budget.try_reserve(&entry, "failure"),
            Err(DataLayerError::TimedOut(_))
        ));
        assert_eq!(budget.snapshot().capacity_rejected_total, 1);
        assert_eq!(budget.snapshot().reserved_bytes, size.total);
        assert_eq!(budget.snapshot().active_jobs, 1);
        assert_eq!(budget.jobs.available_permits(), jobs - 1);
        drop(first);
        assert_eq!(budget.snapshot().reserved_bytes, 0);
        assert_eq!(budget.jobs.available_permits(), jobs);
        assert_eq!(budget.bytes.available_permits(), limit);
        drop(budget.try_reserve(&entry, "failure").unwrap());
    }
}

#[test]
fn dead_letter_encoding_bounds_and_environment_cannot_overflow() {
    assert!(checked_encoding_size(usize::MAX, 0).is_none());
    assert!(checked_encoding_size(usize::MAX / 6, 0).is_none());
    assert!(checked_encoding_size(0, usize::MAX).is_none());
    assert!(checked_encoding_size(usize::MAX / 7, 1).is_none());
    assert!(checked_encoding_size(0, 0).unwrap().total > 0);
    assert_eq!(configured_limit(None, 4, 128), 4);
    assert_eq!(configured_limit(Some("0"), 4, 128), 4);
    assert_eq!(configured_limit(Some("invalid"), 4, 128), 4);
    assert_eq!(configured_limit(Some(" 2 "), 4, 128), 2);
    assert_eq!(configured_limit(Some("99999999999"), 4, 128), 128);
    assert_eq!(
        configured_limit(Some(&u128::MAX.to_string()), 4, maximum_budget_bytes()),
        maximum_budget_bytes()
    );
    let budget = DeadLetterEncodingBudget::new(usize::MAX, usize::MAX);
    assert_eq!(budget.snapshot().limit_bytes, maximum_budget_bytes());
    assert_eq!(budget.snapshot().job_limit, MAX_ENCODING_JOBS);
}

#[test]
fn dead_letter_encoding_bounded_writer_grows_geometrically_and_stops_at_limit() {
    let mut writer = BoundedJsonWriter::new(4096);
    let mut allocations = 0;
    for _ in 0..4096 {
        let previous_capacity = writer.bytes.capacity();
        writer.write_all(b"x").unwrap();
        allocations += usize::from(previous_capacity != writer.bytes.capacity());
    }
    assert!(allocations <= 13, "allocations: {allocations}");
    assert!(writer.write_all(b"y").is_err());
    assert_eq!(writer.bytes.len(), 4096);
    assert!(writer.bytes.iter().all(|byte| *byte == b'x'));
}

#[tokio::test]
async fn dead_letter_encoding_unpolled_cancellation_releases_reservation() {
    let entry = test_entry();
    let budget = Arc::new(DeadLetterEncodingBudget::new(4096, 1));
    let reservation = budget.try_reserve(&entry, "failure").unwrap();
    let future = reservation.encode_owned(entry, "failure".to_string());
    assert_eq!(budget.snapshot().active_jobs, 1);
    drop(future);
    assert_eq!(budget.snapshot().active_jobs, 0);
    assert_eq!(budget.snapshot().reserved_bytes, 0);
    assert_eq!(budget.snapshot().encoded_total, 0);
}

#[tokio::test]
async fn dead_letter_encoding_running_cancellation_holds_budget_until_closure_exits() {
    let entry = test_entry();
    let budget = Arc::new(DeadLetterEncodingBudget::new(4096, 1));
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    *budget.encode_hook.lock().unwrap() = Some(Box::new(move || {
        let _ = started_tx.send(());
        release_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    }));
    let reservation = budget.try_reserve(&entry, "failure").unwrap();
    let task = tokio::spawn(reservation.encode_owned(entry, "failure".to_string()));
    tokio::time::timeout(Duration::from_secs(2), started_rx)
        .await
        .unwrap()
        .unwrap();
    task.abort();
    assert!(matches!(task.await, Err(error) if error.is_cancelled()));
    assert_eq!(budget.snapshot().active_jobs, 1);
    assert!(budget.snapshot().reserved_bytes > 0);
    assert!(budget.try_reserve(&test_entry(), "failure").is_err());
    release_tx.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while budget.snapshot().active_jobs != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(budget.snapshot().reserved_bytes, 0);
    assert_eq!(budget.snapshot().encoded_total, 1);
}

#[tokio::test]
async fn dead_letter_encoding_panic_releases_input_and_reservation() {
    let entry = test_entry();
    let budget = Arc::new(DeadLetterEncodingBudget::new(4096, 1));
    *budget.encode_hook.lock().unwrap() = Some(Box::new(|| panic!("encoding test panic")));
    let result = budget
        .try_reserve(&entry, "failure")
        .unwrap()
        .encode_owned(entry, "failure".to_string())
        .await;
    assert!(matches!(result, Err(DataLayerError::UnexpectedValue(_))));
    assert_eq!(budget.snapshot().reserved_bytes, 0);
    assert_eq!(budget.snapshot().active_jobs, 0);
    assert_eq!(budget.snapshot().encoded_total, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dead_letter_encoding_concurrent_reservations_have_no_hidden_waiting_queue() {
    const TASKS: usize = 16;
    let entry = Arc::new(test_entry());
    let size = encoding_size(&entry, "failure").unwrap();
    let budget = Arc::new(DeadLetterEncodingBudget::new(size.total * 2, 2));
    let ready = Arc::new(tokio::sync::Barrier::new(TASKS + 1));
    let release = Arc::new(tokio::sync::Barrier::new(TASKS + 1));
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..TASKS {
        let entry = Arc::clone(&entry);
        let budget = Arc::clone(&budget);
        let ready = Arc::clone(&ready);
        let release = Arc::clone(&release);
        tasks.spawn(async move {
            let reservation = budget.try_reserve(&entry, "failure");
            ready.wait().await;
            release.wait().await;
            reservation.is_ok()
        });
    }
    tokio::time::timeout(Duration::from_secs(2), ready.wait())
        .await
        .unwrap();
    assert_eq!(budget.snapshot().active_jobs, 2);
    assert_eq!(budget.snapshot().reserved_bytes, size.total * 2);
    assert_eq!(
        budget.snapshot().capacity_rejected_total,
        (TASKS - 2) as u64
    );
    release.wait().await;
    let mut admitted = 0;
    while let Some(result) = tasks.join_next().await {
        admitted += usize::from(result.unwrap());
    }
    assert_eq!(admitted, 2);
    assert_eq!(budget.snapshot().reserved_bytes, 0);
    assert_eq!(budget.snapshot().active_jobs, 0);
}
