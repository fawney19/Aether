use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::{
    parse_usage_background_runtime_blocking_threads, parse_usage_background_runtime_threads,
    spawn_on_usage_background_runtime, usage_background_runtime_blocking_threads,
};

#[tokio::test]
async fn usage_background_runtime_runs_on_dedicated_named_threads() {
    let thread_name = spawn_on_usage_background_runtime(async move {
        std::thread::current()
            .name()
            .unwrap_or_default()
            .to_string()
    })
    .await
    .expect("background task should complete");

    assert_eq!(thread_name, "aether-usage-runtime");
}

#[test]
fn usage_background_runtime_threads_are_configurable() {
    assert_eq!(parse_usage_background_runtime_threads(None), 8);
    assert_eq!(parse_usage_background_runtime_threads(Some("12")), 12);
    assert_eq!(parse_usage_background_runtime_threads(Some("0")), 8);
    assert_eq!(
        parse_usage_background_runtime_threads(Some("not-a-number")),
        8
    );
    assert_eq!(parse_usage_background_runtime_threads(Some("999")), 64);
}

#[test]
fn usage_background_runtime_blocking_threads_are_bounded() {
    assert_eq!(parse_usage_background_runtime_blocking_threads(None), 16);
    assert_eq!(
        parse_usage_background_runtime_blocking_threads(Some("0")),
        16
    );
    assert_eq!(
        parse_usage_background_runtime_blocking_threads(Some("32")),
        32
    );
    assert_eq!(
        parse_usage_background_runtime_blocking_threads(Some("999")),
        128
    );
    assert_eq!(
        parse_usage_background_runtime_blocking_threads(Some("not-a-number")),
        16
    );
}

#[tokio::test]
async fn usage_background_runtime_does_not_exceed_blocking_thread_budget() {
    let configured_limit = usage_background_runtime_blocking_threads();
    let submissions = configured_limit.saturating_add(2).min(20);
    let expected_started = submissions.min(configured_limit);
    let active = Arc::new(AtomicUsize::new(0));
    let max_active = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(AtomicUsize::new(0));
    let release = Arc::new(AtomicBool::new(false));
    let mut handles = Vec::with_capacity(submissions);

    for _ in 0..submissions {
        let active = Arc::clone(&active);
        let max_active = Arc::clone(&max_active);
        let started = Arc::clone(&started);
        let release = Arc::clone(&release);
        handles.push(spawn_on_usage_background_runtime(async move {
            tokio::task::spawn_blocking(move || {
                let current = active.fetch_add(1, Ordering::AcqRel) + 1;
                max_active.fetch_max(current, Ordering::AcqRel);
                started.fetch_add(1, Ordering::AcqRel);
                while !release.load(Ordering::Acquire) {
                    std::thread::park_timeout(Duration::from_millis(1));
                }
                active.fetch_sub(1, Ordering::AcqRel);
            })
            .await
            .expect("bounded blocking task should complete");
        }));
    }

    tokio::time::timeout(Duration::from_secs(5), async {
        while started.load(Ordering::Acquire) < expected_started {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("blocking pool should start tasks within the budget");

    assert!(
        max_active.load(Ordering::Acquire) <= configured_limit,
        "blocking pool exceeded configured limit: max={} limit={configured_limit}",
        max_active.load(Ordering::Acquire)
    );

    release.store(true, Ordering::Release);
    for handle in handles {
        tokio::time::timeout(Duration::from_secs(5), handle)
            .await
            .expect("blocking task should stop after release")
            .expect("blocking task should not panic");
    }
}
