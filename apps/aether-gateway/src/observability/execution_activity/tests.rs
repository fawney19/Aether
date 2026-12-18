use super::*;

fn begin(history: &mut History, at_us: u64, id: &str, provider: &str) -> GuardIdentity {
    history.begin(at_us, id, provider, Some(provider), Some("requested-model"))
}

fn value(history: &mut History, at_us: u64) -> Value {
    history.snapshot(at_us, 0)
}

#[test]
fn rpm_has_an_exact_rolling_window_and_never_extrapolates_startup() {
    let mut history = History::default();
    let a = begin(&mut history, 0, "a", "provider");
    history.release(1, a);
    let b = begin(&mut history, 30_000_000, "b", "provider");
    history.release(30_000_001, b);
    let early = value(&mut history, 30_000_001);
    assert_eq!(early["providers"][0]["requests_per_minute"], 2);
    assert_eq!(early["coverage"], "complete");
    assert!(early["observed_window_seconds"].as_f64().unwrap() < 60.0);
    assert_eq!(
        value(&mut history, WINDOW_US - 1)["providers"][0]["requests_per_minute"],
        2
    );
    assert_eq!(
        value(&mut history, WINDOW_US)["providers"][0]["requests_per_minute"],
        1
    );
    assert!(value(&mut history, 90_000_000)["providers"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        value(&mut history, 90_000_000)["observed_window_seconds"],
        60.0
    );
}

#[test]
fn overlapping_guards_and_sequential_retries_count_one_request() {
    let mut history = History::default();
    let a = begin(&mut history, 0, "request", "provider");
    let b = begin(&mut history, 1, "request", "provider");
    let c = begin(&mut history, 2, "other-request", "provider");
    assert_eq!(
        value(&mut history, 2)["providers"][0]["current_concurrency"],
        2
    );
    assert_eq!(
        value(&mut history, 2)["providers"][0]["requests_per_minute"],
        2
    );
    history.release(3, a);
    assert_eq!(
        value(&mut history, 3)["models"][0]["current_concurrency"],
        2
    );
    history.release(4, b);
    history.release(5, c);
    let retry = begin(&mut history, 6, "request", "provider");
    let result = value(&mut history, 6);
    assert_eq!(result["providers"][0]["requests_per_minute"], 2);
    assert_eq!(result["models"][0]["current_concurrency"], 1);
    history.release(7, retry);
}

#[test]
fn failover_counts_each_provider_but_deduplicates_the_requested_model() {
    let mut history = History::default();
    let first = begin(&mut history, 0, "request", "first");
    let second = begin(&mut history, 1, "request", "second");
    let result = value(&mut history, 2);
    assert_eq!(result["providers"].as_array().unwrap().len(), 2);
    assert_eq!(result["providers"][0]["requests_per_minute"], 1);
    assert_eq!(result["providers"][1]["current_concurrency"], 1);
    assert_eq!(result["models"][0]["requests_per_minute"], 1);
    assert_eq!(result["models"][0]["current_concurrency"], 1);
    history.release(3, first);
    history.release(4, second);
}

#[test]
fn long_stream_retains_concurrency_and_retry_does_not_restart_model_rpm() {
    let mut history = History::default();
    let stream = begin(&mut history, 0, "request", "provider");
    let result = value(&mut history, 2 * WINDOW_US);
    assert_eq!(result["providers"][0]["requests_per_minute"], 0);
    assert_eq!(result["models"][0]["current_concurrency"], 1);
    history.release(2 * WINDOW_US + 1, stream);
    let retry = begin(&mut history, 2 * WINDOW_US + 2, "request", "provider");
    let result = value(&mut history, 2 * WINDOW_US + 2);
    assert_eq!(result["providers"][0]["requests_per_minute"], 0);
    assert_eq!(result["models"][0]["requests_per_minute"], 0);
    assert_eq!(result["models"][0]["current_concurrency"], 1);
    history.release(2 * WINDOW_US + 3, retry);
    assert!(value(&mut history, 3 * WINDOW_US + 3)["models"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(history.requests.is_empty());
    assert!(history.expirations.is_empty());
    assert_eq!(history.request_dimensions, 0);
}

#[test]
fn cancellation_drop_releases_concurrency_but_keeps_rpm() {
    let activity = Arc::new(ExecutionActivity::default());
    let guard = activity.begin("request", "provider", Some("Provider name"), None);
    assert_eq!(
        activity.snapshot()["providers"][0]["current_concurrency"],
        1
    );
    drop(guard);
    let result = activity.snapshot();
    assert_eq!(result["providers"][0]["current_concurrency"], 0);
    assert_eq!(result["providers"][0]["requests_per_minute"], 1);
    assert_eq!(result["providers"][0]["provider"], "Provider name");
    assert!(result["models"][0]["model"].is_null());
}

#[test]
fn retry_cleanup_entries_stay_bounded_and_idle_memory_is_released() {
    let mut history = History::default();
    for n in 0..1_000 {
        let guard = begin(&mut history, n, "request", "provider");
        history.release(n, guard);
    }
    assert_eq!(history.expirations.len(), 3);
    value(&mut history, WINDOW_US);
    assert_eq!(history.expirations.len(), 1);
    assert_eq!(history.requests.len(), 1);
    value(&mut history, WINDOW_US + 1_000);
    assert!(history.requests.is_empty());
    assert!(history.providers.is_empty());
    assert!(history.models.is_empty());
    assert!(history.expirations.is_empty());
    assert_eq!(history.request_dimensions, 0);
}

#[test]
fn sampling_limits_report_incomplete_coverage_until_unobserved_work_expires() {
    let mut history = History::default();
    history.request_dimensions = MAX_REQUEST_DIMENSIONS;
    let untracked = begin(&mut history, 0, "request", "provider");
    assert_eq!(value(&mut history, 1)["coverage"], "partial");
    assert_eq!(value(&mut history, 2 * WINDOW_US)["coverage"], "partial");
    history.release(2 * WINDOW_US, untracked);
    assert_eq!(value(&mut history, 2 * WINDOW_US)["coverage"], "complete");
    history.request_dimensions = 0;
    let long_id = "x".repeat(MAX_LABEL_BYTES + 1);
    let untracked = begin(&mut history, 3 * WINDOW_US, &long_id, "provider");
    history.release(3 * WINDOW_US, untracked);
    assert_eq!(
        value(&mut history, 4 * WINDOW_US - 1)["coverage"],
        "partial"
    );
    assert_eq!(value(&mut history, 4 * WINDOW_US)["coverage"], "complete");
}
