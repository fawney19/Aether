use aether_gateway_frontdoor::HttpConnectionBudgetSnapshot;
use aether_runtime_base::{MetricKind, MetricLabel, MetricSample};

pub(super) fn http_connection_metric_samples(
    snapshot: &HttpConnectionBudgetSnapshot,
) -> Vec<MetricSample> {
    vec![
        MetricSample::new(
            "gateway_http_connections_limit",
            "Maximum admitted inbound TCP connections across gateway listeners.",
            MetricKind::Gauge,
            u64::try_from(snapshot.limit).unwrap_or(u64::MAX),
        ),
        MetricSample::new(
            "gateway_http_connections_in_flight",
            "Currently admitted inbound TCP connections, including upgraded connections.",
            MetricKind::Gauge,
            u64::try_from(snapshot.in_flight).unwrap_or(u64::MAX),
        ),
        MetricSample::new(
            "gateway_http_connections_high_watermark",
            "Highest simultaneous admitted inbound TCP connection count.",
            MetricKind::Gauge,
            u64::try_from(snapshot.high_watermark).unwrap_or(u64::MAX),
        ),
        MetricSample::new(
            "gateway_http_connections_rejected_total",
            "Inbound TCP connections closed because the connection budget was full.",
            MetricKind::Counter,
            snapshot.rejected_total,
        ),
        MetricSample::new(
            "gateway_http_connections_accept_errors_total",
            "Listener accept errors retried with bounded backoff.",
            MetricKind::Counter,
            snapshot.accept_errors_total,
        ),
    ]
}

pub(super) fn task_supervisor_metric_samples(
    snapshot: &aether_task_runtime::TaskSupervisorMetricsSnapshot,
) -> Vec<MetricSample> {
    let unexpected_exits_total = snapshot
        .completed_total
        .saturating_add(snapshot.panicked_total)
        .saturating_add(snapshot.aborted_total);
    let mut samples = vec![
        MetricSample::new(
            "gateway_background_tasks_active",
            "Current active background tasks supervised by the gateway task supervisor.",
            MetricKind::Gauge,
            snapshot.active_tasks,
        ),
        MetricSample::new(
            "gateway_background_tasks_supervised_total",
            "Total background tasks registered with the gateway task supervisor.",
            MetricKind::Counter,
            snapshot.supervised_total,
        ),
        MetricSample::new(
            "gateway_background_tasks_completed_total",
            "Total supervised gateway background tasks that returned without supervisor cancellation.",
            MetricKind::Counter,
            snapshot.completed_total,
        ),
        MetricSample::new(
            "gateway_background_tasks_panicked_total",
            "Total supervised gateway background tasks that ended with a panic.",
            MetricKind::Counter,
            snapshot.panicked_total,
        ),
        MetricSample::new(
            "gateway_background_tasks_aborted_total",
            "Total supervised gateway background tasks that were externally aborted.",
            MetricKind::Counter,
            snapshot.aborted_total,
        ),
        MetricSample::new(
            "gateway_background_tasks_cancelled_total",
            "Total supervised gateway background tasks cancelled by supervisor shutdown.",
            MetricKind::Counter,
            snapshot.cancelled_total,
        ),
        MetricSample::new(
            "gateway_background_tasks_unexpected_exits_total",
            "Total supervised gateway background tasks that exited without supervisor shutdown.",
            MetricKind::Counter,
            unexpected_exits_total,
        ),
    ];

    for task in &snapshot.tasks {
        let labels = vec![MetricLabel::new("task_key", task.task_name)];
        let task_unexpected_exits_total = task
            .completed_total
            .saturating_add(task.panicked_total)
            .saturating_add(task.aborted_total);
        samples.push(
            MetricSample::new(
                "gateway_background_task_active",
                "Current active supervised gateway background tasks by task key.",
                MetricKind::Gauge,
                task.active_tasks,
            )
            .with_labels(labels.clone()),
        );
        samples.push(
            MetricSample::new(
                "gateway_background_task_supervised_total",
                "Total supervised gateway background tasks registered by task key.",
                MetricKind::Counter,
                task.supervised_total,
            )
            .with_labels(labels.clone()),
        );
        samples.push(
            MetricSample::new(
                "gateway_background_task_completed_total",
                "Total supervised gateway background tasks that returned by task key.",
                MetricKind::Counter,
                task.completed_total,
            )
            .with_labels(labels.clone()),
        );
        samples.push(
            MetricSample::new(
                "gateway_background_task_panicked_total",
                "Total supervised gateway background tasks that panicked by task key.",
                MetricKind::Counter,
                task.panicked_total,
            )
            .with_labels(labels.clone()),
        );
        samples.push(
            MetricSample::new(
                "gateway_background_task_aborted_total",
                "Total supervised gateway background tasks externally aborted by task key.",
                MetricKind::Counter,
                task.aborted_total,
            )
            .with_labels(labels.clone()),
        );
        samples.push(
            MetricSample::new(
                "gateway_background_task_cancelled_total",
                "Total supervised gateway background tasks cancelled by supervisor shutdown by task key.",
                MetricKind::Counter,
                task.cancelled_total,
            )
            .with_labels(labels.clone()),
        );
        samples.push(
            MetricSample::new(
                "gateway_background_task_unexpected_exits_total",
                "Total supervised gateway background tasks that exited without supervisor shutdown by task key.",
                MetricKind::Counter,
                task_unexpected_exits_total,
            )
            .with_labels(labels.clone()),
        );
        samples.push(
            MetricSample::new(
                "gateway_background_task_singleton_lease_contention_total",
                "Total singleton lease acquisition attempts blocked by another owner by task key.",
                MetricKind::Counter,
                task.singleton_lease_contention_total,
            )
            .with_labels(labels.clone()),
        );
        samples.push(
            MetricSample::new(
                "gateway_background_task_singleton_lease_lost_total",
                "Total singleton leases lost while a gateway background task was running by task key.",
                MetricKind::Counter,
                task.singleton_lease_lost_total,
            )
            .with_labels(labels.clone()),
        );
        samples.push(
            MetricSample::new(
                "gateway_background_task_singleton_lease_error_total",
                "Total singleton lease backend errors observed by gateway background task key.",
                MetricKind::Counter,
                task.singleton_lease_error_total,
            )
            .with_labels(labels),
        );
    }

    samples
}
