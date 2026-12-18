use super::*;

#[test]
fn stream_capture_budget_is_shared_and_released_on_drop() {
    let budget = StreamCaptureBudget::new(12);
    let mut provider = StreamBodyCapture::with_budget(Arc::clone(&budget));
    let mut client = StreamBodyCapture::with_budget(Arc::clone(&budget));
    let mut provider_truncated = false;
    let mut client_truncated = false;
    provider.append(b"12345678", 64, &mut provider_truncated);
    client.append(b"abcdefgh", 64, &mut client_truncated);
    assert_eq!(&*provider, b"12345678");
    assert_eq!(&*client, b"abcd");
    assert!(!provider_truncated);
    assert!(client_truncated);
    assert_eq!(budget.available.load(Ordering::Relaxed), 0);
    drop(provider);
    client.append(b"later", 64, &mut client_truncated);
    assert_eq!(&*client, b"abcd");
    drop(client);
    assert_eq!(budget.available.load(Ordering::Relaxed), 12);
}

#[test]
fn stream_capture_budget_charges_capacity_and_reallocation_overlap() {
    let budget = StreamCaptureBudget::new(16);
    let mut capture = StreamBodyCapture::with_budget(Arc::clone(&budget));
    let mut truncated = false;
    capture.append(b"1234", 64, &mut truncated);
    capture.append(b"5", 64, &mut truncated);
    assert_eq!(capture.bytes.capacity(), 8);
    assert_eq!(budget.available.load(Ordering::Relaxed), 8);
    capture.append(b"6789", 64, &mut truncated);
    assert_eq!(&*capture, b"12345678");
    assert!(truncated);
    assert_eq!(budget.available.load(Ordering::Relaxed), 8);
    drop(capture);
    assert_eq!(budget.available.load(Ordering::Relaxed), 16);
}

#[test]
fn stream_capture_budget_zero_disables_capture_without_allocating() {
    let budget = StreamCaptureBudget::new(0);
    let mut capture = StreamBodyCapture::with_budget(budget);
    let mut truncated = false;
    capture.append(b"data", 64, &mut truncated);
    assert!(capture.is_empty());
    assert_eq!(capture.bytes.capacity(), 0);
    assert!(truncated);
}

#[test]
fn stream_capture_budget_exhaustion_uses_existing_spare_capacity() {
    let budget = StreamCaptureBudget::new(14);
    let mut capture = StreamBodyCapture::with_budget(budget);
    let mut truncated = false;
    capture.append(b"1234", 64, &mut truncated);
    capture.append(b"5", 64, &mut truncated);
    assert_eq!(capture.bytes.capacity(), 8);
    capture.append(b"6789", 64, &mut truncated);
    assert_eq!(&*capture, b"12345678");
    assert_eq!(capture.bytes.capacity(), 8);
    assert!(truncated);
}

#[test]
fn stream_capture_budget_local_limit_keeps_a_contiguous_prefix() {
    let budget = StreamCaptureBudget::new(128);
    let mut capture = StreamBodyCapture::with_budget(Arc::clone(&budget));
    let mut truncated = false;
    capture.append(b"abcdef", 3, &mut truncated);
    assert_eq!(&*capture, b"abc");
    assert!(truncated);
    assert_eq!(budget.available.load(Ordering::Relaxed), 125);
}

#[test]
fn stream_capture_budget_concurrent_growth_and_drop_never_exceeds_capacity() {
    const LIMIT: usize = 256;
    const THREADS: usize = 8;
    let budget = StreamCaptureBudget::new(LIMIT);
    let barrier = std::sync::Barrier::new(THREADS);
    let held = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for index in 0..THREADS {
            let budget = &budget;
            let barrier = &barrier;
            let held = &held;
            scope.spawn(move || {
                for _ in 0..32 {
                    let mut capture = StreamBodyCapture::with_budget(Arc::clone(budget));
                    let mut truncated = false;
                    barrier.wait();
                    capture.append(&[1; 16], LIMIT, &mut truncated);
                    capture.append(&[2; 48], LIMIT, &mut truncated);
                    held.fetch_add(capture.bytes.capacity(), Ordering::SeqCst);
                    barrier.wait();
                    if index == 0 {
                        let retained = held.load(Ordering::SeqCst);
                        assert!(retained <= LIMIT);
                        assert_eq!(retained + budget.available.load(Ordering::Relaxed), LIMIT,);
                    }
                    barrier.wait();
                    drop(capture);
                    barrier.wait();
                    if index == 0 {
                        assert_eq!(budget.available.load(Ordering::Relaxed), LIMIT);
                        held.store(0, Ordering::SeqCst);
                    }
                    barrier.wait();
                }
            });
        }
    });
}
