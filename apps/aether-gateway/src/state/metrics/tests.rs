use super::{
    merge_usage_counter_health_snapshots, usage_counter_pending_health_metric_samples_with_timeout,
    usage_queue_health_metric_samples_with_timeout, usage_runtime_metric_samples, AppState,
    MetricKind, MetricSample, METRIC_SNAPSHOT_TTL,
    USAGE_COUNTER_EXACT_HEALTH_METRICS_MAX_STALENESS, USAGE_COUNTER_EXACT_HEALTH_METRICS_TTL,
};
use aether_data_contracts::repository::usage::{
    UsageCounterHealthSnapshot, UsageCounterPendingHealthSnapshot,
};
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn http_connection_budget_is_optional_and_shared_by_app_state_clones() {
    let state = AppState::new().expect("app state should build");
    assert!(state.http_connection_budget.is_none());
    let budget = Arc::new(aether_gateway_frontdoor::HttpConnectionBudget::new(1));
    let state = state.with_http_connection_budget(Arc::clone(&budget));
    let cloned = state.clone();
    assert!(Arc::ptr_eq(
        cloned.http_connection_budget.as_ref().unwrap(),
        &budget,
    ));

    let connection = budget.try_admit(()).expect("first connection admitted");
    assert!(cloned
        .http_connection_budget
        .as_ref()
        .unwrap()
        .try_admit(())
        .is_err());
    let samples = state.collect_metric_samples().await;
    for (name, expected) in [
        ("gateway_http_connections_limit", 1),
        ("gateway_http_connections_in_flight", 1),
        ("gateway_http_connections_high_watermark", 1),
        ("gateway_http_connections_rejected_total", 1),
        ("gateway_http_connections_accept_errors_total", 0),
    ] {
        assert_eq!(
            samples
                .iter()
                .find(|sample| sample.name == name)
                .unwrap()
                .value,
            expected,
        );
    }
    drop(connection);
    assert_eq!(budget.snapshot().in_flight, 0);
}

#[test]
fn http_connection_metrics_export_all_budget_counters() {
    let samples = super::http_connection_metric_samples(
        &aether_gateway_frontdoor::HttpConnectionBudgetSnapshot {
            limit: 4096,
            in_flight: 11,
            high_watermark: 30,
            rejected_total: 7,
            accept_errors_total: 3,
        },
    );
    for (name, kind, value) in [
        ("gateway_http_connections_limit", MetricKind::Gauge, 4096),
        ("gateway_http_connections_in_flight", MetricKind::Gauge, 11),
        (
            "gateway_http_connections_high_watermark",
            MetricKind::Gauge,
            30,
        ),
        (
            "gateway_http_connections_rejected_total",
            MetricKind::Counter,
            7,
        ),
        (
            "gateway_http_connections_accept_errors_total",
            MetricKind::Counter,
            3,
        ),
    ] {
        let matching = samples
            .iter()
            .filter(|sample| sample.name == name)
            .collect::<Vec<_>>();
        assert_eq!(matching.len(), 1);
        assert_eq!((matching[0].kind, matching[0].value), (kind, value));
    }
}

#[test]
fn usage_runtime_metrics_export_queue_payload_limit_and_attempt_counters() {
    let mut snapshot = crate::usage::UsageRuntimeMetricsSnapshot::default();
    snapshot.queue_payload_max_bytes = 1024 * 1024;
    snapshot.queue_payload_downgraded_total = 11;
    snapshot.queue_payload_rejected_total = 3;
    snapshot.enqueue_retry_permanent_failure_total = 2;
    let samples = usage_runtime_metric_samples(&snapshot);
    for (name, kind, value) in [
        (
            "usage_runtime_queue_payload_max_bytes",
            MetricKind::Gauge,
            1024 * 1024,
        ),
        (
            "usage_runtime_queue_payload_downgraded_total",
            MetricKind::Counter,
            11,
        ),
        (
            "usage_runtime_queue_payload_rejected_total",
            MetricKind::Counter,
            3,
        ),
        (
            "usage_runtime_enqueue_retry_permanent_failure_total",
            MetricKind::Counter,
            2,
        ),
    ] {
        let matching = samples
            .iter()
            .filter(|sample| sample.name == name)
            .collect::<Vec<_>>();
        assert_eq!(
            matching.len(),
            1,
            "each payload metric must be emitted once"
        );
        assert_eq!((matching[0].kind, matching[0].value), (kind, value));
    }
}

#[test]
fn usage_runtime_metrics_export_first_byte_batch_counters() {
    let mut snapshot = crate::usage::UsageRuntimeMetricsSnapshot::default();
    snapshot.first_byte_persistence_batch_flush_total = 7;
    snapshot.first_byte_persistence_batch_records_total = 896;
    snapshot.first_byte_persistence_max_batch_size = 128;
    snapshot.first_byte_persistence_batch_failed_total = 2;

    let samples = usage_runtime_metric_samples(&snapshot);
    let value = |name: &str| {
        samples
            .iter()
            .find(|sample| sample.name == name)
            .map(|sample| (sample.kind, sample.value))
            .expect("first-byte batch metric should be exported")
    };

    assert_eq!(
        value("usage_runtime_first_byte_persistence_batch_flush_total"),
        (MetricKind::Counter, 7)
    );
    assert_eq!(
        value("usage_runtime_first_byte_persistence_batch_records_total"),
        (MetricKind::Counter, 896)
    );
    assert_eq!(
        value("usage_runtime_first_byte_persistence_max_batch_size"),
        (MetricKind::Gauge, 128)
    );
    assert_eq!(
        value("usage_runtime_first_byte_persistence_batch_failed_total"),
        (MetricKind::Counter, 2)
    );
}

#[test]
fn usage_runtime_metrics_export_lifecycle_submission_health() {
    let mut snapshot = crate::usage::UsageRuntimeMetricsSnapshot::default();
    snapshot.lifecycle_submission_capacity = 32_768;
    snapshot.lifecycle_submission_workers = 64;
    snapshot.lifecycle_submission_pending = 123;
    snapshot.lifecycle_submission_max_pending = 4_567;
    snapshot.lifecycle_submission_enqueued_total = 20_000;
    snapshot.lifecycle_submission_coalesced_total = 18_000;
    snapshot.lifecycle_submission_overflow_total = 3;
    snapshot.lifecycle_submission_processed_total = 19_877;
    snapshot.ordered_lifecycle_pending = 321;
    snapshot.ordered_lifecycle_max_pending = 8_765;
    snapshot.pending_persistence_capacity = 65_536;
    snapshot.pending_persistence_pending = 222;
    snapshot.pending_persistence_max_pending = 7_654;
    snapshot.pending_persistence_batch_flush_total = 40;
    snapshot.pending_persistence_batch_records_total = 10_000;
    snapshot.pending_persistence_max_batch_size = 512;
    snapshot.pending_persistence_batch_failed_total = 2;
    snapshot.pending_persistence_retried_total = 9;
    snapshot.pending_persistence_overflow_total = 4;

    let samples = usage_runtime_metric_samples(&snapshot);
    let value = |name: &str| {
        samples
            .iter()
            .find(|sample| sample.name == name)
            .map(|sample| (sample.kind, sample.value))
            .expect("lifecycle submission metric should be exported")
    };

    assert_eq!(
        value("usage_runtime_lifecycle_submission_capacity"),
        (MetricKind::Gauge, 32_768)
    );
    assert_eq!(
        value("usage_runtime_lifecycle_submission_workers"),
        (MetricKind::Gauge, 64)
    );
    assert_eq!(
        value("usage_runtime_lifecycle_submission_pending"),
        (MetricKind::Gauge, 123)
    );
    assert_eq!(
        value("usage_runtime_lifecycle_submission_max_pending"),
        (MetricKind::Gauge, 4_567)
    );
    assert_eq!(
        value("usage_runtime_lifecycle_submission_enqueued_total"),
        (MetricKind::Counter, 20_000)
    );
    assert_eq!(
        value("usage_runtime_lifecycle_submission_coalesced_total"),
        (MetricKind::Counter, 18_000)
    );
    assert_eq!(
        value("usage_runtime_lifecycle_submission_overflow_total"),
        (MetricKind::Counter, 3)
    );
    assert_eq!(
        value("usage_runtime_lifecycle_submission_processed_total"),
        (MetricKind::Counter, 19_877)
    );
    assert_eq!(
        value("usage_runtime_ordered_lifecycle_pending"),
        (MetricKind::Gauge, 321)
    );
    assert_eq!(
        value("usage_runtime_ordered_lifecycle_max_pending"),
        (MetricKind::Gauge, 8_765)
    );
    assert_eq!(
        value("usage_runtime_pending_persistence_capacity"),
        (MetricKind::Gauge, 65_536)
    );
    assert_eq!(
        value("usage_runtime_pending_persistence_pending"),
        (MetricKind::Gauge, 222)
    );
    assert_eq!(
        value("usage_runtime_pending_persistence_max_pending"),
        (MetricKind::Gauge, 7_654)
    );
    assert_eq!(
        value("usage_runtime_pending_persistence_batch_flush_total"),
        (MetricKind::Counter, 40)
    );
    assert_eq!(
        value("usage_runtime_pending_persistence_batch_records_total"),
        (MetricKind::Counter, 10_000)
    );
    assert_eq!(
        value("usage_runtime_pending_persistence_max_batch_size"),
        (MetricKind::Gauge, 512)
    );
    assert_eq!(
        value("usage_runtime_pending_persistence_batch_failed_total"),
        (MetricKind::Counter, 2)
    );
    assert_eq!(
        value("usage_runtime_pending_persistence_retried_total"),
        (MetricKind::Counter, 9)
    );
    assert_eq!(
        value("usage_runtime_pending_persistence_overflow_total"),
        (MetricKind::Counter, 4)
    );
}

#[test]
fn cached_usage_counter_health_keeps_pending_fields_fresh() {
    let mut pending_by_kind = std::collections::BTreeMap::new();
    pending_by_kind.insert("api_key".to_string(), 3);
    let pending = UsageCounterPendingHealthSnapshot {
        pending_rows: 3,
        oldest_pending_created_at_unix_secs: Some(1_050),
        pending_by_kind: pending_by_kind.clone(),
    };
    let exact = UsageCounterHealthSnapshot {
        pending_rows: 99,
        processed_rows: 42,
        oldest_pending_created_at_unix_secs: Some(1),
        latest_processed_at_unix_secs: Some(1_100),
        pending_by_kind: std::collections::BTreeMap::new(),
    };

    assert_eq!(
        merge_usage_counter_health_snapshots(pending, exact),
        UsageCounterHealthSnapshot {
            pending_rows: 3,
            processed_rows: 42,
            oldest_pending_created_at_unix_secs: Some(1_050),
            latest_processed_at_unix_secs: Some(1_100),
            pending_by_kind,
        }
    );
}

#[tokio::test]
async fn admin_usage_counter_health_reuses_recent_exact_snapshot() {
    let state = AppState::new().expect("app state should build");
    *state
        .usage_counter_exact_health_metric_snapshot
        .write()
        .await = Some((
        std::time::Instant::now(),
        UsageCounterHealthSnapshot {
            pending_rows: 99,
            processed_rows: 42,
            oldest_pending_created_at_unix_secs: Some(1),
            latest_processed_at_unix_secs: Some(1_100),
            pending_by_kind: std::collections::BTreeMap::new(),
        },
    ));
    state.mark_usage_counter_exact_health_metric_attempt();

    let snapshot = state
        .read_cached_usage_counter_health()
        .await
        .expect("cached health read should succeed");

    assert_eq!(snapshot.pending_rows, 0);
    assert_eq!(snapshot.oldest_pending_created_at_unix_secs, None);
    assert_eq!(snapshot.processed_rows, 42);
    assert_eq!(snapshot.latest_processed_at_unix_secs, Some(1_100));
}

#[tokio::test]
async fn admin_usage_counter_health_serves_bounded_stale_exact_snapshot_during_backoff() {
    let state = AppState::new().expect("app state should build");
    *state
        .usage_counter_exact_health_metric_snapshot
        .write()
        .await = Some((
        std::time::Instant::now() - USAGE_COUNTER_EXACT_HEALTH_METRICS_TTL - Duration::from_secs(1),
        UsageCounterHealthSnapshot {
            processed_rows: 42,
            latest_processed_at_unix_secs: Some(1_100),
            ..UsageCounterHealthSnapshot::default()
        },
    ));
    state.mark_usage_counter_exact_health_metric_attempt();

    let snapshot = state
        .read_cached_usage_counter_health()
        .await
        .expect("bounded stale health should remain available during retry backoff");

    assert_eq!(snapshot.processed_rows, 42);
    assert_eq!(snapshot.latest_processed_at_unix_secs, Some(1_100));
}

#[tokio::test]
async fn admin_usage_counter_health_rejects_exact_snapshot_past_max_staleness() {
    let state = AppState::new().expect("app state should build");
    *state
        .usage_counter_exact_health_metric_snapshot
        .write()
        .await = Some((
        std::time::Instant::now()
            - USAGE_COUNTER_EXACT_HEALTH_METRICS_MAX_STALENESS
            - Duration::from_secs(1),
        UsageCounterHealthSnapshot {
            processed_rows: 42,
            latest_processed_at_unix_secs: Some(1_100),
            ..UsageCounterHealthSnapshot::default()
        },
    ));
    state.mark_usage_counter_exact_health_metric_attempt();

    let err = state
        .read_cached_usage_counter_health()
        .await
        .expect_err("an over-age exact snapshot must not be returned during retry backoff");

    assert!(matches!(
        err,
        aether_data_runtime::DataLayerError::TimedOut(_)
    ));
}

#[tokio::test]
async fn admin_usage_counter_health_does_not_report_default_exact_values_after_failed_refresh() {
    let state = AppState::new().expect("app state should build");
    state.mark_usage_counter_exact_health_metric_attempt();

    let err = state
        .read_cached_usage_counter_health()
        .await
        .expect_err("a recent failed refresh must remain unavailable");

    assert!(matches!(
        err,
        aether_data_runtime::DataLayerError::TimedOut(_)
    ));
}

#[test]
fn stale_or_missing_exact_health_snapshot_uses_short_retry_backoff() {
    let state = AppState::new().expect("app state should build");
    let stale_created_at = std::time::Instant::now() - USAGE_COUNTER_EXACT_HEALTH_METRICS_TTL;
    state.mark_usage_counter_exact_health_metric_attempt();
    assert!(!state.usage_counter_exact_health_metric_refresh_is_due(None));
    assert!(!state.usage_counter_exact_health_metric_refresh_is_due(Some(stale_created_at)));

    *state
        .usage_counter_exact_health_metric_last_attempt
        .lock()
        .expect("last attempt lock should be available") =
        Some(std::time::Instant::now() - Duration::from_secs(6));

    assert!(state.usage_counter_exact_health_metric_refresh_is_due(None));
    assert!(state.usage_counter_exact_health_metric_refresh_is_due(Some(stale_created_at)));
    assert!(
        !state.usage_counter_exact_health_metric_refresh_is_due(Some(std::time::Instant::now()))
    );
}

#[tokio::test]
async fn metric_snapshot_prewarm_failure_allows_immediate_admin_retry() {
    let state = AppState::new().expect("app state should build");

    assert!(
        !state
            .prewarm_metric_snapshot_with_exact_refresh(std::future::ready(Err(
                aether_data_runtime::DataLayerError::TimedOut(
                    "test exact refresh failure".to_string()
                ),
            )))
            .await
    );
    assert!(state
        .usage_counter_exact_health_metric_last_attempt
        .lock()
        .expect("last attempt lock should be available")
        .is_none());

    state
        .read_cached_usage_counter_health()
        .await
        .expect("admin read should retry immediately after failed prewarm");
}

#[tokio::test]
async fn metric_samples_include_auth_snapshot_load_gate() {
    let state = AppState::new().expect("app state should build");
    assert!(state.prewarm_metric_snapshot().await);
    let samples = state.metric_samples().await;

    assert!(samples.iter().any(|sample| {
        sample.name == "concurrency_available_permits"
            && sample
                .labels
                .iter()
                .any(|label| label.key == "gate" && label.value == "gateway_auth_snapshot_load")
    }));
}

#[tokio::test]
async fn metric_samples_include_request_body_buffer_budget_usage() {
    let state = AppState::new().expect("app state should build");
    let _permit = Arc::clone(&state.request_body_buffer_budget)
        .acquire_many_owned(2)
        .await
        .expect("request body budget should be open");
    assert!(state.prewarm_metric_snapshot().await);
    let samples = state.metric_samples().await;

    assert!(samples.iter().any(|sample| {
        sample.name == "request_body_buffer_in_use_bytes"
            && sample.value
                == u64::try_from(2 * crate::state::REQUEST_BODY_BUFFER_PERMIT_BYTES)
                    .unwrap_or(u64::MAX)
    }));
}

#[tokio::test]
async fn metric_samples_reuse_recent_snapshot() {
    let state = AppState::new().expect("app state should build");
    assert!(state.prewarm_metric_snapshot().await);
    let first = state.metric_samples().await;
    let _permit = Arc::clone(&state.request_body_buffer_budget)
        .acquire_many_owned(2)
        .await
        .expect("request body budget should be open");
    let second = state.metric_samples().await;

    assert_eq!(first, second);
    assert!(state.metric_snapshot.read().await.is_some());
}

#[tokio::test]
async fn metric_snapshot_prewarm_populates_low_frequency_exact_counter_metrics() {
    let state = AppState::new().expect("app state should build");

    assert!(state.prewarm_metric_snapshot().await);
    assert!(state
        .usage_counter_exact_health_metric_snapshot
        .read()
        .await
        .is_some());
    let samples = state.metric_samples().await;
    assert!(samples
        .iter()
        .any(|sample| sample.name == "usage_counter_outbox_processed_rows"));
    assert!(samples
        .iter()
        .any(|sample| sample.name == "usage_counter_outbox_latest_processed_at_unix_secs"));
    assert!(samples
        .iter()
        .any(|sample| sample.name == "usage_counter_exact_health_snapshot_age_seconds"));
}

#[tokio::test]
async fn stale_metric_samples_return_immediately_while_background_refreshes() {
    let state = AppState::new().expect("app state should build");
    let stale_sample = MetricSample::new(
        "stale_metric_snapshot_test",
        "Test-only stale metric snapshot marker.",
        MetricKind::Gauge,
        1,
    );
    let stale_created_at = std::time::Instant::now()
        .checked_sub(METRIC_SNAPSHOT_TTL + Duration::from_millis(1))
        .expect("stale timestamp should be representable");
    *state.metric_snapshot.write().await = Some((stale_created_at, vec![stale_sample.clone()]));

    let returned = tokio::time::timeout(Duration::from_millis(100), state.metric_samples())
        .await
        .expect("stale scrape should return without awaiting refresh I/O");
    assert_eq!(returned, vec![stale_sample]);

    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let refreshed =
                state
                    .metric_snapshot
                    .read()
                    .await
                    .as_ref()
                    .is_some_and(|(_, samples)| {
                        samples
                            .iter()
                            .all(|sample| sample.name != "stale_metric_snapshot_test")
                    });
            if refreshed {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("background metric refresh should replace the stale snapshot");
}

#[tokio::test]
async fn metric_samples_fail_open_while_initial_snapshot_refresh_is_in_progress() {
    let state = AppState::new().expect("app state should build");
    let _refresh_guard = state.metric_snapshot_refresh.lock().await;

    let samples = tokio::time::timeout(Duration::from_millis(100), state.metric_samples())
        .await
        .expect("contending scrape should not wait for the initial refresh");

    assert_eq!(samples.len(), 1);
    assert_eq!(samples[0].name, "service_up");
    assert_eq!(samples[0].value, 1);
    assert!(state.metric_snapshot.read().await.is_none());
}

#[tokio::test]
async fn usage_queue_health_metrics_timeout_fails_open() {
    let samples = tokio::time::timeout(
        Duration::from_millis(100),
        usage_queue_health_metric_samples_with_timeout(
            Duration::from_millis(1),
            std::future::pending::<Result<crate::usage::UsageQueueHealthSnapshot, ()>>(),
        ),
    )
    .await
    .expect("metrics timeout wrapper should remain bounded");

    assert_eq!(samples.len(), 1);
    assert_eq!(samples[0].name, "usage_queue_health_unavailable");
    assert_eq!(samples[0].value, 1);
}

#[tokio::test]
async fn usage_counter_health_metrics_timeout_fails_open() {
    let samples = tokio::time::timeout(
        Duration::from_millis(100),
        usage_counter_pending_health_metric_samples_with_timeout(
            Duration::from_millis(1),
            std::future::pending::<Result<UsageCounterPendingHealthSnapshot, ()>>(),
            1_000,
        ),
    )
    .await
    .expect("metrics timeout wrapper should remain bounded");

    assert_eq!(samples.len(), 1);
    assert_eq!(samples[0].name, "usage_counter_health_unavailable");
    assert_eq!(samples[0].value, 1);
}
