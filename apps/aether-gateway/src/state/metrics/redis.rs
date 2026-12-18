use crate::usage;
use aether_runtime_base::{MetricKind, MetricLabel, MetricSample};
use aether_runtime_state::RedisRuntimeDiagnostics;

pub(super) fn redis_runtime_metric_samples(
    snapshot: Option<&RedisRuntimeDiagnostics>,
    unavailable: bool,
) -> Vec<MetricSample> {
    let labels = vec![MetricLabel::new("backend", "redis")];
    let enabled = u64::from(snapshot.is_some() || unavailable);
    let mut samples = vec![
        MetricSample::new(
            "redis_runtime_enabled",
            "Whether the gateway runtime state backend is Redis.",
            MetricKind::Gauge,
            enabled,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_health_unavailable",
            "Whether Redis runtime diagnostics could not be read for this scrape.",
            MetricKind::Gauge,
            u64::from(unavailable),
        )
        .with_labels(labels.clone()),
    ];

    let Some(snapshot) = snapshot else {
        samples.extend(redis_runtime_zero_metric_samples(labels));
        return samples;
    };

    let keyspace_total = snapshot
        .keyspace_hits
        .unwrap_or_default()
        .saturating_add(snapshot.keyspace_misses.unwrap_or_default());
    let hit_rate_basis_points = snapshot
        .keyspace_hits
        .unwrap_or_default()
        .saturating_mul(10_000)
        .checked_div(keyspace_total)
        .unwrap_or_default();
    let memory_usage_basis_points = snapshot
        .maxmemory_bytes
        .filter(|maxmemory| *maxmemory > 0)
        .map(|maxmemory| {
            snapshot
                .used_memory_bytes
                .unwrap_or_default()
                .saturating_mul(10_000)
                / maxmemory
        })
        .unwrap_or_default();

    samples.extend([
        MetricSample::new(
            "redis_runtime_connected_clients",
            "Number of clients currently connected to Redis.",
            MetricKind::Gauge,
            snapshot.connected_clients.unwrap_or_default(),
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_blocked_clients",
            "Number of Redis clients currently blocked by blocking commands.",
            MetricKind::Gauge,
            snapshot.blocked_clients.unwrap_or_default(),
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_total_connections_received",
            "Total number of Redis connections received by the server.",
            MetricKind::Counter,
            snapshot.total_connections_received.unwrap_or_default(),
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_rejected_connections_total",
            "Total number of Redis connections rejected by maxclients.",
            MetricKind::Counter,
            snapshot.rejected_connections.unwrap_or_default(),
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_total_commands_processed",
            "Total Redis commands processed by the server.",
            MetricKind::Counter,
            snapshot.total_commands_processed.unwrap_or_default(),
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_instantaneous_ops_per_sec",
            "Redis instantaneous operations per second.",
            MetricKind::Gauge,
            snapshot.instantaneous_ops_per_sec.unwrap_or_default(),
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_total_error_replies",
            "Total Redis error replies returned by the server.",
            MetricKind::Counter,
            snapshot.total_error_replies.unwrap_or_default(),
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_expired_keys_total",
            "Total number of Redis keys expired by the server.",
            MetricKind::Counter,
            snapshot.expired_keys.unwrap_or_default(),
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_evicted_keys_total",
            "Total number of Redis keys evicted by maxmemory policy.",
            MetricKind::Counter,
            snapshot.evicted_keys.unwrap_or_default(),
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_keyspace_hits_total",
            "Total number of Redis keyspace hits.",
            MetricKind::Counter,
            snapshot.keyspace_hits.unwrap_or_default(),
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_keyspace_misses_total",
            "Total number of Redis keyspace misses.",
            MetricKind::Counter,
            snapshot.keyspace_misses.unwrap_or_default(),
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_keyspace_hit_rate_basis_points",
            "Redis keyspace hit rate in basis points, where 10000 means 100 percent.",
            MetricKind::Gauge,
            hit_rate_basis_points,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_used_memory_bytes",
            "Redis used memory in bytes.",
            MetricKind::Gauge,
            snapshot.used_memory_bytes.unwrap_or_default(),
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_maxmemory_bytes",
            "Redis configured maxmemory in bytes, or 0 when unlimited.",
            MetricKind::Gauge,
            snapshot.maxmemory_bytes.unwrap_or_default(),
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_memory_usage_basis_points",
            "Redis memory usage relative to maxmemory in basis points, where 10000 means 100 percent; 0 when maxmemory is unlimited.",
            MetricKind::Gauge,
            memory_usage_basis_points,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_memory_fragmentation_ratio_basis_points",
            "Redis memory fragmentation ratio scaled by 10000.",
            MetricKind::Gauge,
            snapshot
                .memory_fragmentation_ratio_basis_points
                .unwrap_or_default(),
        )
        .with_labels(labels.clone()),
    ]);

    for lane in &snapshot.lanes {
        let lane_labels = vec![
            MetricLabel::new("backend", "redis"),
            MetricLabel::new("lane", lane.lane),
        ];
        samples.push(
            MetricSample::new(
                "redis_runtime_lane_command_errors_total",
                "Total Redis runtime command errors by connection lane.",
                MetricKind::Counter,
                lane.command_errors,
            )
            .with_labels(lane_labels.clone()),
        );
        samples.push(
            MetricSample::new(
                "redis_runtime_lane_command_count_total",
                "Total Redis runtime commands observed by connection lane.",
                MetricKind::Counter,
                lane.command_count,
            )
            .with_labels(lane_labels.clone()),
        );
        samples.push(
            MetricSample::new(
                "redis_runtime_lane_command_latency_ms_sum",
                "Cumulative Redis runtime command latency in milliseconds by connection lane.",
                MetricKind::Counter,
                lane.command_latency_total_ms,
            )
            .with_labels(lane_labels.clone()),
        );
        samples.push(
            MetricSample::new(
                "redis_runtime_lane_command_latency_ms_count",
                "Total Redis runtime command latency observations by connection lane.",
                MetricKind::Counter,
                lane.command_count,
            )
            .with_labels(lane_labels.clone()),
        );
        samples.push(
            MetricSample::new(
                "redis_runtime_lane_command_latency_ms_max",
                "Maximum Redis runtime command latency in milliseconds by connection lane since process start.",
                MetricKind::Gauge,
                lane.command_latency_max_ms,
            )
            .with_labels(lane_labels.clone()),
        );
        for bucket in &lane.command_latency_buckets {
            let mut bucket_labels = lane_labels.clone();
            bucket_labels.push(MetricLabel::new(
                "le",
                bucket
                    .le_ms
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "+Inf".to_string()),
            ));
            samples.push(
                MetricSample::new(
                    "redis_runtime_lane_command_latency_ms_bucket",
                    "Cumulative Redis runtime command latency histogram bucket by connection lane.",
                    MetricKind::Counter,
                    bucket.count,
                )
                .with_labels(bucket_labels),
            );
        }
        samples.push(
            MetricSample::new(
                "redis_runtime_lane_command_timeouts_total",
                "Total Redis runtime command timeouts by connection lane.",
                MetricKind::Counter,
                lane.command_timeouts,
            )
            .with_labels(lane_labels),
        );
    }

    samples
}

fn redis_runtime_zero_metric_samples(labels: Vec<MetricLabel>) -> Vec<MetricSample> {
    vec![
        MetricSample::new(
            "redis_runtime_connected_clients",
            "Number of clients currently connected to Redis.",
            MetricKind::Gauge,
            0,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_blocked_clients",
            "Number of Redis clients currently blocked by blocking commands.",
            MetricKind::Gauge,
            0,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_used_memory_bytes",
            "Redis used memory in bytes.",
            MetricKind::Gauge,
            0,
        )
        .with_labels(labels.clone()),
        MetricSample::new(
            "redis_runtime_memory_usage_basis_points",
            "Redis memory usage relative to maxmemory in basis points, where 10000 means 100 percent; 0 when maxmemory is unlimited.",
            MetricKind::Gauge,
            0,
        )
        .with_labels(labels),
    ]
}
