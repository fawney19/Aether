use aether_data_runtime::SqlDatabaseConfig;
use aether_gateway::UsageRuntimeConfig;
use clap::Args as ClapArgs;

use super::capacity::{
    automatic_usage_queue_workers, usage_queue_worker_database_cap,
    usage_worker_record_concurrency_database_cap, MAX_USAGE_QUEUE_WORKERS,
};
use super::cli::{NodeRoleArg, RuntimeBackendArg};

#[derive(ClapArgs, Debug, Clone)]
pub(super) struct GatewayUsageArgs {
    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_QUEUE_TERMINAL_EVENTS",
        default_value_t = true
    )]
    pub(super) queue_terminal_events: bool,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_QUEUE_LIFECYCLE_EVENTS",
        default_value_t = true
    )]
    pub(super) queue_lifecycle_events: bool,

    #[arg(long, env = "AETHER_GATEWAY_USAGE_QUEUE_WORKERS", value_name = "COUNT")]
    pub(super) queue_workers: Option<usize>,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_QUEUE_WORKER_AUTOSCALE_ENABLED",
        default_value_t = true
    )]
    pub(super) queue_worker_autoscale_enabled: bool,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_QUEUE_WORKER_MAX_COUNT",
        value_name = "COUNT",
        default_value = "32"
    )]
    pub(super) queue_worker_max_count: Option<usize>,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_WORKER_RECORD_CONCURRENCY_LIMIT",
        value_name = "COUNT",
        default_value = "32"
    )]
    pub(super) worker_record_concurrency_limit: Option<usize>,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_QUEUE_WORKER_SCALE_INTERVAL_MS",
        default_value_t = 1_000
    )]
    pub(super) queue_worker_scale_interval_ms: u64,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_QUEUE_WORKER_IDLE_SCALE_DOWN_TICKS",
        default_value_t = 30
    )]
    pub(super) queue_worker_idle_scale_down_ticks: u64,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_QUEUE_STREAM_KEY",
        default_value = "usage:events"
    )]
    pub(super) queue_stream_key: String,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_QUEUE_GROUP",
        default_value = "usage_consumers"
    )]
    pub(super) queue_group: String,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_QUEUE_DLQ_STREAM_KEY",
        default_value = "usage:events:dlq"
    )]
    pub(super) queue_dlq_stream_key: String,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_QUEUE_STREAM_MAXLEN",
        default_value_t = 200_000
    )]
    pub(super) queue_stream_maxlen: usize,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_QUEUE_PAYLOAD_MAX_BYTES",
        default_value_t = 1024 * 1024
    )]
    pub(super) queue_payload_max_bytes: usize,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_QUEUE_BATCH_SIZE",
        default_value_t = 128
    )]
    pub(super) queue_batch_size: usize,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_QUEUE_BLOCK_MS",
        default_value_t = 500
    )]
    pub(super) queue_block_ms: u64,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_QUEUE_RECLAIM_IDLE_MS",
        default_value_t = 60_000
    )]
    pub(super) queue_reclaim_idle_ms: u64,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_QUEUE_RECLAIM_COUNT",
        default_value_t = 128
    )]
    pub(super) queue_reclaim_count: usize,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_QUEUE_RECLAIM_INTERVAL_MS",
        default_value_t = 5_000
    )]
    pub(super) queue_reclaim_interval_ms: u64,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_TERMINAL_SUBMISSION_MAX_IN_FLIGHT",
        default_value_t = 1_024
    )]
    pub(super) terminal_submission_max_in_flight: u64,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_TERMINAL_ENQUEUE_MAX_IN_FLIGHT",
        default_value_t = 1_024
    )]
    pub(super) terminal_enqueue_max_in_flight: u64,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_LIFECYCLE_ENQUEUE_MAX_IN_FLIGHT",
        default_value_t = 512
    )]
    pub(super) lifecycle_enqueue_max_in_flight: u64,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_LIFECYCLE_ENQUEUE_DELAY_MS",
        default_value_t = 1_000
    )]
    pub(super) lifecycle_enqueue_delay_ms: u64,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_RETRY_DEFERRED_LIFECYCLE_EVENTS",
        default_value_t = true
    )]
    pub(super) retry_deferred_lifecycle_events: bool,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_ENQUEUE_RETRY_BUFFER_CAPACITY",
        default_value_t = 131_072
    )]
    pub(super) enqueue_retry_buffer_capacity: usize,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_ENQUEUE_RETRY_WORKERS",
        default_value_t = 8
    )]
    pub(super) enqueue_retry_workers: usize,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_ENQUEUE_RETRY_INITIAL_BACKOFF_MS",
        default_value_t = 3_000
    )]
    pub(super) enqueue_retry_initial_backoff_ms: u64,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_ENQUEUE_RETRY_MAX_BACKOFF_MS",
        default_value_t = 10_000
    )]
    pub(super) enqueue_retry_max_backoff_ms: u64,
}

impl GatewayUsageArgs {
    pub(super) fn effective_queue_workers(
        &self,
        node_role: NodeRoleArg,
        max_in_flight_requests: Option<usize>,
        distributed_request_limit: Option<usize>,
        database: Option<&SqlDatabaseConfig>,
        database_is_isolated: bool,
    ) -> usize {
        if let Some(queue_workers) = self.queue_workers {
            return queue_workers.clamp(1, MAX_USAGE_QUEUE_WORKERS);
        }
        if !self.queue_terminal_events && !self.queue_lifecycle_events {
            return 1;
        }
        automatic_usage_queue_workers(
            node_role,
            max_in_flight_requests,
            distributed_request_limit,
            database,
            database_is_isolated,
        )
    }

    pub(super) fn effective_queue_worker_max_count(
        &self,
        node_role: NodeRoleArg,
        database: Option<&SqlDatabaseConfig>,
        worker_count: usize,
        database_is_isolated: bool,
    ) -> usize {
        if !self.queue_worker_autoscale_enabled {
            return worker_count.clamp(1, MAX_USAGE_QUEUE_WORKERS);
        }
        self.queue_worker_max_count
            .unwrap_or_else(|| {
                usage_queue_worker_database_cap(node_role, database, database_is_isolated)
            })
            .max(1)
            .min(usage_queue_worker_database_cap(
                node_role,
                database,
                database_is_isolated,
            ))
            .clamp(worker_count.max(1), MAX_USAGE_QUEUE_WORKERS)
    }

    pub(super) fn runtime_state_blocking_stream_lanes(
        &self,
        node_role: NodeRoleArg,
        database: Option<&SqlDatabaseConfig>,
        worker_max_count: usize,
    ) -> Option<usize> {
        if !node_role.spawns_background_tasks()
            || (!self.queue_terminal_events && !self.queue_lifecycle_events)
            || database.is_none()
        {
            return None;
        }
        Some(worker_max_count.clamp(1, MAX_USAGE_QUEUE_WORKERS))
    }

    pub(super) fn effective_worker_record_concurrency_limit(
        &self,
        node_role: NodeRoleArg,
        database: Option<&SqlDatabaseConfig>,
        database_is_isolated: bool,
    ) -> Option<usize> {
        if let Some(limit) = self.worker_record_concurrency_limit {
            if limit == 0 {
                return None;
            }
            return Some(
                limit
                    .min(MAX_USAGE_QUEUE_WORKERS)
                    .min(
                        usage_worker_record_concurrency_database_cap(
                            node_role,
                            database,
                            database_is_isolated,
                        )
                        .unwrap_or(MAX_USAGE_QUEUE_WORKERS),
                    )
                    .max(1),
            );
        }
        if !node_role.spawns_background_tasks()
            || (!self.queue_terminal_events && !self.queue_lifecycle_events)
        {
            return None;
        }
        usage_worker_record_concurrency_database_cap(node_role, database, database_is_isolated)
    }

    pub(super) fn to_config(
        &self,
        role: NodeRoleArg,
        backend: RuntimeBackendArg,
        worker_count: usize,
        worker_max_count: usize,
        worker_record_concurrency_limit: Option<usize>,
    ) -> UsageRuntimeConfig {
        // Frontdoor processes do not run queue workers. Only a shared backend
        // can hand events to a different process. Otherwise use the usage
        // runtime's direct persistence path so terminal events reach settlement.
        let can_consume = role.spawns_background_tasks() || backend == RuntimeBackendArg::Redis;
        UsageRuntimeConfig {
            enabled: true,
            queue_terminal_events: self.queue_terminal_events && can_consume,
            queue_lifecycle_events: self.queue_lifecycle_events && can_consume,
            worker_count: worker_count.clamp(1, MAX_USAGE_QUEUE_WORKERS),
            worker_autoscale_enabled: self.queue_worker_autoscale_enabled,
            worker_max_count: worker_max_count.clamp(worker_count.max(1), MAX_USAGE_QUEUE_WORKERS),
            worker_record_concurrency_limit,
            worker_scale_interval_ms: self.queue_worker_scale_interval_ms.max(1),
            worker_idle_scale_down_ticks: self.queue_worker_idle_scale_down_ticks.max(1),
            stream_key: self.queue_stream_key.trim().to_string(),
            consumer_group: self.queue_group.trim().to_string(),
            dlq_stream_key: self.queue_dlq_stream_key.trim().to_string(),
            stream_maxlen: self.queue_stream_maxlen.max(1),
            queue_payload_max_bytes: self.queue_payload_max_bytes,
            consumer_batch_size: self.queue_batch_size.max(1),
            consumer_block_ms: self.queue_block_ms.max(1),
            reclaim_idle_ms: self.queue_reclaim_idle_ms.max(1),
            reclaim_count: self.queue_reclaim_count.max(1),
            reclaim_interval_ms: self.queue_reclaim_interval_ms.max(1),
            terminal_submission_max_in_flight: self.terminal_submission_max_in_flight.max(1),
            terminal_enqueue_max_in_flight: self.terminal_enqueue_max_in_flight.max(1),
            lifecycle_enqueue_max_in_flight: self.lifecycle_enqueue_max_in_flight.max(1),
            lifecycle_enqueue_delay_ms: self.lifecycle_enqueue_delay_ms,
            retry_deferred_lifecycle_events: self.retry_deferred_lifecycle_events,
            enqueue_retry_buffer_capacity: self.enqueue_retry_buffer_capacity.max(1),
            enqueue_retry_workers: self.enqueue_retry_workers.clamp(1, 64),
            enqueue_retry_initial_backoff_ms: self.enqueue_retry_initial_backoff_ms.max(1),
            enqueue_retry_max_backoff_ms: self
                .enqueue_retry_max_backoff_ms
                .max(self.enqueue_retry_initial_backoff_ms.max(1)),
        }
    }
}
