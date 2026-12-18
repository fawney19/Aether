use crate::usage;
use aether_data_contracts::repository::usage::{
    UsageCounterHealthSnapshot, UsageCounterPendingHealthSnapshot,
};
use aether_runtime_base::{MetricKind, MetricLabel, MetricSample};
use std::time::Duration;

fn usage_queue_health_metric_samples(
    snapshot: &usage::UsageQueueHealthSnapshot,
) -> Vec<MetricSample> {
    let labels = vec![
        MetricLabel::new("stream", snapshot.stream_key.clone()),
        MetricLabel::new("group", snapshot.consumer_group.clone()),
    ];
    let dlq_labels = vec![MetricLabel::new("stream", snapshot.dlq_stream_key.clone())];
    vec![
        MetricSample::new(
            "usage_queue_health_unavailable",
            "Whether usage runtime queue health could not be read for this scrape.",
            MetricKind::Gauge,
            0,
        ),
        MetricSample::new(
            "usage_queue_enabled",
            "Whether the usage runtime queue is enabled.",
            MetricKind::Gauge,
            u64::from(snapshot.enabled),
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "usage_queue_configured",
            "Whether a runtime queue backend is configured for usage workers.",
            MetricKind::Gauge,
            u64::from(snapshot.configured),
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "usage_queue_stream_length",
            "Current number of entries retained in the usage runtime stream.",
            MetricKind::Gauge,
            snapshot.stream_length,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "usage_queue_group_pending",
            "Current number of usage runtime stream entries pending acknowledgement.",
            MetricKind::Gauge,
            snapshot.group_pending,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "usage_queue_group_lag",
            "Current number of usage runtime stream entries not yet delivered to the consumer group.",
            MetricKind::Gauge,
            snapshot.group_lag.unwrap_or_default(),
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "usage_queue_oldest_pending_idle_ms",
            "Idle milliseconds for the oldest pending usage runtime stream entry.",
            MetricKind::Gauge,
            snapshot.oldest_pending_idle_ms.unwrap_or_default(),
        )
        .with_labels(labels),
        MetricSample::new(
            "usage_queue_dlq_length",
            "Current number of retained usage runtime dead-letter stream entries.",
            MetricKind::Gauge,
            snapshot.dlq_length,
        )
        .with_labels(dlq_labels),
    ]
}

pub(super) async fn usage_queue_health_metric_samples_with_timeout<F, E>(
    timeout: Duration,
    future: F,
) -> Vec<MetricSample>
where
    F: std::future::Future<Output = Result<usage::UsageQueueHealthSnapshot, E>>,
{
    match tokio::time::timeout(timeout, future).await {
        Ok(Ok(snapshot)) => usage_queue_health_metric_samples(&snapshot),
        Ok(Err(_)) | Err(_) => vec![MetricSample::new(
            "usage_queue_health_unavailable",
            "Whether usage runtime queue health could not be read for this scrape.",
            MetricKind::Gauge,
            1,
        )],
    }
}

fn usage_counter_pending_health_metric_samples(
    snapshot: &UsageCounterPendingHealthSnapshot,
    now_unix_secs: u64,
) -> Vec<MetricSample> {
    let oldest_pending_age_secs = snapshot
        .oldest_pending_created_at_unix_secs
        .filter(|_| snapshot.pending_rows > 0)
        .map(|created_at| now_unix_secs.saturating_sub(created_at))
        .unwrap_or_default();
    let mut samples = vec![
        MetricSample::new(
            "usage_counter_health_unavailable",
            "Whether usage counter outbox health could not be read for this scrape.",
            MetricKind::Gauge,
            0,
        ),
        MetricSample::new(
            "usage_counter_outbox_pending_rows",
            "Number of usage counter outbox rows waiting to be flushed.",
            MetricKind::Gauge,
            snapshot.pending_rows,
        ),
        MetricSample::new(
            "usage_counter_outbox_oldest_pending_age_seconds",
            "Age of the oldest pending usage counter outbox row in seconds.",
            MetricKind::Gauge,
            oldest_pending_age_secs,
        ),
        MetricSample::new(
            "usage_counter_outbox_oldest_pending_created_at_unix_secs",
            "Unix timestamp of the oldest pending usage counter outbox row.",
            MetricKind::Gauge,
            snapshot
                .oldest_pending_created_at_unix_secs
                .filter(|_| snapshot.pending_rows > 0)
                .unwrap_or_default(),
        ),
    ];
    for (kind, pending_rows) in &snapshot.pending_by_kind {
        samples.push(
            MetricSample::new(
                "usage_counter_outbox_pending_rows_by_kind",
                "Number of pending usage counter outbox rows by counter kind.",
                MetricKind::Gauge,
                *pending_rows,
            )
            .with_labels(vec![MetricLabel::new("kind", kind.clone())]),
        );
    }
    samples
}

pub(super) fn usage_counter_exact_health_metric_samples(
    snapshot: &UsageCounterHealthSnapshot,
    snapshot_age_secs: u64,
) -> Vec<MetricSample> {
    vec![
        MetricSample::new(
            "usage_counter_outbox_processed_rows",
            "Number of usage counter outbox rows already processed, refreshed at low frequency.",
            MetricKind::Gauge,
            snapshot.processed_rows,
        ),
        MetricSample::new(
            "usage_counter_outbox_latest_processed_at_unix_secs",
            "Unix timestamp of the latest processed usage counter outbox row, refreshed at low frequency.",
            MetricKind::Gauge,
            snapshot.latest_processed_at_unix_secs.unwrap_or_default(),
        ),
        MetricSample::new(
            "usage_counter_exact_health_snapshot_age_seconds",
            "Age in seconds of the low-frequency exact usage counter health snapshot.",
            MetricKind::Gauge,
            snapshot_age_secs,
        ),
    ]
}

pub(super) fn merge_usage_counter_health_snapshots(
    pending: UsageCounterPendingHealthSnapshot,
    exact: UsageCounterHealthSnapshot,
) -> UsageCounterHealthSnapshot {
    UsageCounterHealthSnapshot {
        pending_rows: pending.pending_rows,
        processed_rows: exact.processed_rows,
        oldest_pending_created_at_unix_secs: pending.oldest_pending_created_at_unix_secs,
        latest_processed_at_unix_secs: exact.latest_processed_at_unix_secs,
        pending_by_kind: pending.pending_by_kind,
    }
}

pub(super) async fn usage_counter_pending_health_metric_samples_with_timeout<F, E>(
    timeout: Duration,
    future: F,
    now_unix_secs: u64,
) -> Vec<MetricSample>
where
    F: std::future::Future<Output = Result<UsageCounterPendingHealthSnapshot, E>>,
{
    match tokio::time::timeout(timeout, future).await {
        Ok(Ok(snapshot)) => usage_counter_pending_health_metric_samples(&snapshot, now_unix_secs),
        Ok(Err(_)) | Err(_) => vec![MetricSample::new(
            "usage_counter_health_unavailable",
            "Whether usage counter outbox health could not be read for this scrape.",
            MetricKind::Gauge,
            1,
        )],
    }
}
