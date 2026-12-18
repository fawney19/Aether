use crate::data::GatewayDataState;
use crate::usage;
use aether_runtime_base::{MetricKind, MetricLabel, MetricSample};

pub(super) fn database_pool_metric_samples(
    summary: &aether_data_runtime::DatabasePoolSummary,
) -> Vec<MetricSample> {
    let labels = vec![MetricLabel::new("driver", summary.driver.to_string())];
    let usage_basis_points = if summary.usage_rate.is_finite() && summary.usage_rate > 0.0 {
        (summary.usage_rate * 100.0).round() as u64
    } else {
        0
    };
    let under_maintenance_pressure =
        GatewayDataState::database_pool_summary_under_maintenance_pressure(summary);

    vec![
        MetricSample::new(
            "usage_counter_exact_health_unavailable",
            "Whether the low-frequency exact usage counter health snapshot is unavailable.",
            MetricKind::Gauge,
            0,
        ),
        MetricSample::new(
            "database_pool_checked_out_connections",
            "Number of database connections currently checked out from the gateway pool.",
            MetricKind::Gauge,
            summary.checked_out as u64,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "database_pool_idle_connections",
            "Number of idle database connections currently available in the gateway pool.",
            MetricKind::Gauge,
            summary.idle as u64,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "database_pool_size_connections",
            "Current number of database connections opened by the gateway pool.",
            MetricKind::Gauge,
            summary.pool_size as u64,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "database_pool_max_connections",
            "Configured maximum number of database connections for the gateway pool.",
            MetricKind::Gauge,
            summary.max_connections as u64,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "database_pool_usage_basis_points",
            "Database pool usage rate in basis points, where 10000 means 100 percent.",
            MetricKind::Gauge,
            usage_basis_points,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "database_pool_idle_reserve_connections",
            "Idle database connections reserved for foreground traffic before maintenance defers.",
            MetricKind::Gauge,
            GatewayDataState::maintenance_pool_idle_reserve(summary) as u64,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "database_pool_under_maintenance_pressure",
            "Whether maintenance workers should currently defer for foreground database pool capacity.",
            MetricKind::Gauge,
            u64::from(under_maintenance_pressure),
        )
        .with_labels(labels),
    ]
}

pub(super) fn background_database_pool_metric_samples(
    summary: &aether_data_runtime::DatabasePoolSummary,
) -> Vec<MetricSample> {
    let labels = vec![MetricLabel::new("driver", summary.driver.to_string())];
    let usage_basis_points = if summary.usage_rate.is_finite() && summary.usage_rate > 0.0 {
        (summary.usage_rate * 100.0).round() as u64
    } else {
        0
    };

    vec![
        MetricSample::new(
            "background_database_pool_checked_out_connections",
            "Number of database connections checked out from the isolated background pool.",
            MetricKind::Gauge,
            summary.checked_out as u64,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "background_database_pool_idle_connections",
            "Number of idle database connections in the isolated background pool.",
            MetricKind::Gauge,
            summary.idle as u64,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "background_database_pool_max_connections",
            "Configured maximum connections for the isolated background database pool.",
            MetricKind::Gauge,
            summary.max_connections as u64,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "background_database_pool_usage_basis_points",
            "Background database pool usage rate in basis points, where 10000 means 100 percent.",
            MetricKind::Gauge,
            usage_basis_points,
        )
        .with_labels(labels),
    ]
}

pub(super) fn postgres_observability_metric_samples(
    snapshot: Option<&aether_data_runtime::DatabasePostgresObservabilitySnapshot>,
) -> Vec<MetricSample> {
    let labels = vec![MetricLabel::new("driver", "postgres")];
    let available = u64::from(snapshot.is_some());
    let snapshot = snapshot.copied().unwrap_or_default();

    let mut samples = Vec::new();
    let mut push = |name: &'static str, description: &'static str, kind: MetricKind, value: u64| {
        samples.push(MetricSample::new(name, description, kind, value).with_labels(labels.clone()));
    };

    push(
        "postgres_observability_available",
        "Whether Postgres system catalog observability is configured and available.",
        MetricKind::Gauge,
        available,
    );
    push(
        "postgres_observability_unavailable",
        "Whether Postgres system catalog observability could not be read for this scrape.",
        MetricKind::Gauge,
        0,
    );
    push(
        "postgres_active_connections",
        "Number of active connections reported by pg_stat_activity for the current database.",
        MetricKind::Gauge,
        snapshot.active_connections,
    );
    push(
        "postgres_idle_connections",
        "Number of idle connections reported by pg_stat_activity for the current database.",
        MetricKind::Gauge,
        snapshot.idle_connections,
    );
    push(
        "postgres_idle_in_transaction_connections",
        "Number of idle-in-transaction connections reported by pg_stat_activity for the current database.",
        MetricKind::Gauge,
        snapshot.idle_in_transaction_connections,
    );
    push(
        "postgres_waiting_connections",
        "Number of connections currently waiting on an event in pg_stat_activity for the current database.",
        MetricKind::Gauge,
        snapshot.waiting_connections,
    );
    push(
        "postgres_lock_waiting_connections",
        "Number of connections currently waiting on locks in pg_stat_activity for the current database.",
        MetricKind::Gauge,
        snapshot.lock_waiting_connections,
    );
    push(
        "postgres_oldest_active_query_age_ms",
        "Age in milliseconds of the oldest active Postgres query for the current database.",
        MetricKind::Gauge,
        snapshot.oldest_active_query_age_ms,
    );
    push(
        "postgres_oldest_transaction_age_ms",
        "Age in milliseconds of the oldest Postgres transaction for the current database.",
        MetricKind::Gauge,
        snapshot.oldest_transaction_age_ms,
    );
    push(
        "postgres_deadlocks_total",
        "Total Postgres deadlocks reported by pg_stat_database for the current database.",
        MetricKind::Counter,
        snapshot.deadlocks_total,
    );
    push(
        "postgres_block_read_total",
        "Total Postgres heap/index blocks read from storage for the current database.",
        MetricKind::Counter,
        snapshot.block_read_total,
    );
    push(
        "postgres_block_hit_total",
        "Total Postgres heap/index block cache hits for the current database.",
        MetricKind::Counter,
        snapshot.block_hit_total,
    );
    push(
        "postgres_block_cache_hit_rate_basis_points",
        "Postgres block cache hit rate for the current database in basis points.",
        MetricKind::Gauge,
        snapshot.block_cache_hit_rate_basis_points,
    );
    push(
        "postgres_temp_files_total",
        "Total temporary files created by Postgres for the current database.",
        MetricKind::Counter,
        snapshot.temp_files_total,
    );
    push(
        "postgres_temp_bytes_total",
        "Total temporary bytes written by Postgres for the current database.",
        MetricKind::Counter,
        snapshot.temp_bytes_total,
    );
    push(
        "postgres_xact_commit_total",
        "Total committed Postgres transactions for the current database.",
        MetricKind::Counter,
        snapshot.xact_commit_total,
    );
    push(
        "postgres_xact_rollback_total",
        "Total rolled back Postgres transactions for the current database.",
        MetricKind::Counter,
        snapshot.xact_rollback_total,
    );
    push(
        "postgres_wal_observability_available",
        "Whether Postgres WAL statistics are available for this scrape.",
        MetricKind::Gauge,
        snapshot.wal_observability_available,
    );
    push(
        "postgres_wal_observability_unavailable",
        "Whether Postgres WAL statistics could not be read for this scrape.",
        MetricKind::Gauge,
        snapshot.wal_observability_unavailable,
    );
    push(
        "postgres_wal_records_total",
        "Total WAL records reported by Postgres.",
        MetricKind::Counter,
        snapshot.wal_records_total,
    );
    push(
        "postgres_wal_fpi_total",
        "Total WAL full-page images reported by Postgres.",
        MetricKind::Counter,
        snapshot.wal_fpi_total,
    );
    push(
        "postgres_wal_bytes_total",
        "Total WAL bytes reported by Postgres.",
        MetricKind::Counter,
        snapshot.wal_bytes_total,
    );
    push(
        "postgres_wal_buffers_full_total",
        "Total times WAL buffers were full in Postgres.",
        MetricKind::Counter,
        snapshot.wal_buffers_full_total,
    );
    push(
        "postgres_wal_write_total",
        "Total WAL write operations reported by Postgres.",
        MetricKind::Counter,
        snapshot.wal_write_total,
    );
    push(
        "postgres_wal_sync_total",
        "Total WAL sync operations reported by Postgres.",
        MetricKind::Counter,
        snapshot.wal_sync_total,
    );
    push(
        "postgres_wal_write_time_ms_total",
        "Total Postgres WAL write time in milliseconds.",
        MetricKind::Counter,
        snapshot.wal_write_time_ms_total,
    );
    push(
        "postgres_wal_sync_time_ms_total",
        "Total Postgres WAL sync time in milliseconds.",
        MetricKind::Counter,
        snapshot.wal_sync_time_ms_total,
    );
    push(
        "postgres_checkpoint_observability_available",
        "Whether Postgres checkpoint statistics are available for this scrape.",
        MetricKind::Gauge,
        snapshot.checkpoint_observability_available,
    );
    push(
        "postgres_checkpoint_observability_unavailable",
        "Whether Postgres checkpoint statistics could not be read for this scrape.",
        MetricKind::Gauge,
        snapshot.checkpoint_observability_unavailable,
    );
    push(
        "postgres_checkpoints_timed_total",
        "Total timed Postgres checkpoints reported by the checkpointer.",
        MetricKind::Counter,
        snapshot.checkpoints_timed_total,
    );
    push(
        "postgres_checkpoints_requested_total",
        "Total requested Postgres checkpoints reported by the checkpointer.",
        MetricKind::Counter,
        snapshot.checkpoints_requested_total,
    );
    push(
        "postgres_checkpoint_write_time_ms_total",
        "Total Postgres checkpoint write time in milliseconds.",
        MetricKind::Counter,
        snapshot.checkpoint_write_time_ms_total,
    );
    push(
        "postgres_checkpoint_sync_time_ms_total",
        "Total Postgres checkpoint sync time in milliseconds.",
        MetricKind::Counter,
        snapshot.checkpoint_sync_time_ms_total,
    );
    push(
        "postgres_buffers_checkpoint_total",
        "Total buffers written during Postgres checkpoints.",
        MetricKind::Counter,
        snapshot.buffers_checkpoint_total,
    );
    push(
        "postgres_buffers_backend_total",
        "Total Postgres buffers written by backend processes.",
        MetricKind::Counter,
        snapshot.buffers_backend_total,
    );
    push(
        "postgres_statement_observability_available",
        "Whether pg_stat_statements aggregate statistics are available for this scrape.",
        MetricKind::Gauge,
        snapshot.statement_observability_available,
    );
    push(
        "postgres_statement_observability_unavailable",
        "Whether pg_stat_statements aggregate statistics could not be read for this scrape.",
        MetricKind::Gauge,
        snapshot.statement_observability_unavailable,
    );
    push(
        "postgres_statement_top_calls_total",
        "Total calls across the top Postgres statements by execution time.",
        MetricKind::Counter,
        snapshot.statement_top_calls_total,
    );
    push(
        "postgres_statement_top_exec_time_ms_total",
        "Total execution time across the top Postgres statements by execution time.",
        MetricKind::Counter,
        snapshot.statement_top_exec_time_ms_total,
    );
    push(
        "postgres_statement_top_max_mean_exec_time_ms",
        "Maximum mean execution time among the top Postgres statements.",
        MetricKind::Gauge,
        snapshot.statement_top_max_mean_exec_time_ms,
    );
    push(
        "postgres_statement_top_max_exec_time_ms",
        "Maximum execution time among the top Postgres statements.",
        MetricKind::Gauge,
        snapshot.statement_top_max_exec_time_ms,
    );
    push(
        "postgres_statement_top_shared_blks_read_total",
        "Total shared blocks read across the top Postgres statements.",
        MetricKind::Counter,
        snapshot.statement_top_shared_blks_read_total,
    );
    push(
        "postgres_statement_top_shared_blks_hit_total",
        "Total shared block hits across the top Postgres statements.",
        MetricKind::Counter,
        snapshot.statement_top_shared_blks_hit_total,
    );
    push(
        "postgres_statement_top_temp_blks_total",
        "Total temporary blocks across the top Postgres statements.",
        MetricKind::Counter,
        snapshot.statement_top_temp_blks_total,
    );

    samples
}

pub(super) fn postgres_observability_unavailable_metric_samples() -> Vec<MetricSample> {
    let labels = vec![MetricLabel::new("driver", "postgres")];
    vec![
        MetricSample::new(
            "postgres_observability_available",
            "Whether Postgres system catalog observability is configured and available.",
            MetricKind::Gauge,
            0,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "postgres_observability_unavailable",
            "Whether Postgres system catalog observability could not be read for this scrape.",
            MetricKind::Gauge,
            1,
        )
        .with_labels(labels),
    ]
}

pub(super) fn postgres_activity_group_metric_samples(
    groups: &[aether_data_runtime::DatabasePostgresActivityGroup],
) -> Vec<MetricSample> {
    let mut samples = vec![MetricSample::new(
        "postgres_activity_groups_available",
        "Whether grouped pg_stat_activity diagnostics are available for this scrape.",
        MetricKind::Gauge,
        1,
    )
    .with_labels(vec![MetricLabel::new("driver", "postgres")])];

    for (index, group) in groups.iter().enumerate() {
        let labels = vec![
            MetricLabel::new("driver", "postgres"),
            MetricLabel::new("rank", (index + 1).to_string()),
            MetricLabel::new("state", group.state.clone()),
            MetricLabel::new("wait_event_type", group.wait_event_type.clone()),
            MetricLabel::new("wait_event", group.wait_event.clone()),
            MetricLabel::new("query_prefix", group.query_prefix.clone()),
        ];
        samples.push(
            MetricSample::new(
                "postgres_activity_group_connections",
                "Connections in a grouped pg_stat_activity bucket ranked by connection count.",
                MetricKind::Gauge,
                group.connections,
            )
            .with_labels(labels.clone()),
        );
        samples.push(
            MetricSample::new(
                "postgres_activity_group_max_query_age_ms",
                "Maximum query age in milliseconds for a grouped pg_stat_activity bucket.",
                MetricKind::Gauge,
                group.max_query_age_ms,
            )
            .with_labels(labels.clone()),
        );
        samples.push(
            MetricSample::new(
                "postgres_activity_group_max_transaction_age_ms",
                "Maximum transaction age in milliseconds for a grouped pg_stat_activity bucket.",
                MetricKind::Gauge,
                group.max_transaction_age_ms,
            )
            .with_labels(labels),
        );
    }

    samples
}

pub(super) fn postgres_activity_group_unavailable_metric_samples() -> Vec<MetricSample> {
    vec![MetricSample::new(
        "postgres_activity_groups_available",
        "Whether grouped pg_stat_activity diagnostics are available for this scrape.",
        MetricKind::Gauge,
        0,
    )
    .with_labels(vec![MetricLabel::new("driver", "postgres")])]
}
