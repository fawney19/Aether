use super::*;

#[test]
fn event_capture_budget_resize_and_drop_release_estimate() {
    let budget = Arc::new(EventCaptureMemoryBudget::new(16));
    let mut retention = UsageEventCaptureRetention::default();
    assert!(retention.reserve(Arc::clone(&budget), 12));
    assert!(!retention.reserve(Arc::clone(&budget), 17));
    assert_eq!(budget.retained_bytes(), 12);
    assert_eq!(budget.downgraded_total(), 1);
    assert!(retention.reserve(Arc::clone(&budget), 4));
    assert_eq!(budget.retained_bytes(), 4);
    drop(retention);
    assert_eq!(budget.retained_bytes(), 0);
}

#[test]
fn event_capture_budget_unmanaged_clone_skips_estimation_and_empty_clone_is_free() {
    let unmanaged = UsageEventCaptureRetention::default();
    let (_, retained) = unmanaged.clone_for_bodies(|| panic!("unmanaged JSON must not be scanned"));
    assert!(retained);
    let budget = Arc::new(EventCaptureMemoryBudget::new(0));
    let mut managed = UsageEventCaptureRetention::default();
    assert!(managed.reserve(Arc::clone(&budget), 0));
    let (cloned, retained) = managed.clone_for_bodies(|| 0);
    assert!(retained);
    drop((managed, cloned));
    assert_eq!(budget.retained_bytes(), 0);
    assert_eq!(budget.downgraded_total(), 0);
}

#[test]
fn event_capture_budget_estimate_counts_string_and_array_spare_capacity() {
    let mut text = String::with_capacity(1024);
    text.push('x');
    let mut array = Vec::with_capacity(16);
    let expected = text.capacity() + array.capacity() * std::mem::size_of::<Value>();
    array.push(Value::String(text));
    assert_eq!(json_heap_estimate(&Value::Array(array)), expected);
}

#[test]
fn event_capture_budget_parallel_owners_never_exceed_shared_limit() {
    let budget = Arc::new(EventCaptureMemoryBudget::new(1024));
    let barrier = Arc::new(std::sync::Barrier::new(8));
    std::thread::scope(|scope| {
        for _ in 0..8 {
            let budget = Arc::clone(&budget);
            let barrier = Arc::clone(&barrier);
            scope.spawn(move || {
                for _ in 0..100 {
                    let mut retained = UsageEventCaptureRetention::default();
                    barrier.wait();
                    let _ = retained.reserve(Arc::clone(&budget), 400);
                    barrier.wait();
                    assert_eq!(budget.retained_bytes(), 800);
                    barrier.wait();
                    drop(retained);
                    barrier.wait();
                    assert_eq!(budget.retained_bytes(), 0);
                    barrier.wait();
                }
            });
        }
    });
    assert_eq!(budget.retained_bytes(), 0);
    assert_eq!(budget.downgraded_total(), 600);
}
