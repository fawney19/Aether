mod shutdown;

use super::capacity::{
    automatic_gateway_request_concurrency_for_capacity,
    automatic_gateway_request_concurrency_for_parallelism, automatic_sql_pool_config,
    automatic_sql_pool_config_for_parallelism, automatic_usage_queue_workers_for_parallelism,
    usage_database_config_for_role,
};
use super::cli::{
    resolve_database_mode, Args, DataCommand, DatabaseCommand, DatabaseDriverArg, DatabaseModeArg,
    DeploymentTopologyArg, GatewayFrontdoorArgs, GatewayLogDestinationArg, GatewayLogFormatArg,
    GatewayLogRotationArg, GatewayLoggingArgs, GatewayRateLimitArgs, NodeRoleArg,
    RuntimeBackendArg, VideoTaskTruthSourceArg,
};
use super::commands::copy_database_config;
use super::data_config::{validate_gateway_data_encryption_key, GatewayDataArgs};
use super::database::{
    ensure_database_backfills_are_current, ensure_database_schema_is_current,
    pending_backfills_error, pending_schema_error,
};
use super::http::{
    resolve_healthcheck_url, DEFAULT_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS,
    DEFAULT_GATEWAY_HTTP_HEADER_MAX_BYTES, DEFAULT_GATEWAY_HTTP_HEADER_READ_TIMEOUT_MS,
    DEFAULT_GATEWAY_HTTP_MAX_HEADERS, DEFAULT_GATEWAY_LISTENER_SHARDS,
    DEFAULT_GATEWAY_LISTEN_BACKLOG, MAX_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS,
    MAX_GATEWAY_LISTENER_SHARDS, MAX_GATEWAY_LISTEN_BACKLOG,
    MIN_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS, MIN_GATEWAY_LISTEN_BACKLOG,
};
use super::transfer_files::{read_data_import_input_with_limit, write_atomic_private_export};
use super::usage_config::GatewayUsageArgs;
use aether_data_runtime::{DatabaseDriver, SqlDatabaseConfig, SqlPoolConfig};
use aether_gateway::AppState;
use bytes::Bytes;
use clap::Parser;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming as HyperIncoming;
use hyper::{Request as HyperRequest, Response as HyperResponse};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder as HyperServerBuilder;
use std::convert::Infallible;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn test_args() -> Args {
    Args {
        command: None,
        app_port: 8084,
        loopback_only: false,
        listen_backlog: DEFAULT_GATEWAY_LISTEN_BACKLOG,
        listener_shards: DEFAULT_GATEWAY_LISTENER_SHARDS,
        http2_max_concurrent_streams: DEFAULT_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS,
        http_header_read_timeout_ms: DEFAULT_GATEWAY_HTTP_HEADER_READ_TIMEOUT_MS,
        http_header_max_bytes: DEFAULT_GATEWAY_HTTP_HEADER_MAX_BYTES,
        http_max_headers: DEFAULT_GATEWAY_HTTP_MAX_HEADERS,
        http_shutdown_timeout_ms: 30_000,
        usage_shutdown_timeout_ms: 30_000,
        healthcheck: false,
        healthcheck_timeout_ms: 3_000,
        deployment_topology: DeploymentTopologyArg::SingleNode,
        node_role: NodeRoleArg::All,
        migrate: false,
        apply_backfills: false,
        database_mode: None,
        auto_prepare_database: None,
        static_dir: None,
        video_task_truth_source_mode: VideoTaskTruthSourceArg::PythonSyncReport,
        video_task_poller_interval_ms: 5_000,
        video_task_poller_batch_size: 32,
        video_task_store_path: None,
        max_in_flight_requests: None,
        max_http_connections: None,
        max_websocket_connections: None,
        distributed_request_limit: None,
        distributed_websocket_connection_limit: None,
        distributed_request_redis_url: None,
        distributed_request_redis_key_prefix: None,
        distributed_request_lease_ttl_ms: 30_000,
        distributed_request_renew_interval_ms: 10_000,
        distributed_request_command_timeout_ms: 1_000,
        runtime_backend: None,
        runtime_redis_url: None,
        runtime_redis_key_prefix: None,
        runtime_command_timeout_ms: 1_000,
        data: GatewayDataArgs {
            database_driver: None,
            database_url: None,
            postgres_url: None,
            encryption_key: None,
            redis_url: None,
            redis_key_prefix: None,
            postgres_min_connections: None,
            postgres_max_connections: None,
            postgres_acquire_timeout_ms: None,
            postgres_idle_timeout_ms: None,
            postgres_max_lifetime_ms: None,
            postgres_statement_cache_capacity: None,
            postgres_require_ssl: false,
        },
        usage: GatewayUsageArgs {
            queue_terminal_events: true,
            queue_lifecycle_events: true,
            queue_workers: Some(4),
            queue_worker_autoscale_enabled: true,
            queue_worker_max_count: Some(32),
            worker_record_concurrency_limit: Some(32),
            queue_worker_scale_interval_ms: 1_000,
            queue_worker_idle_scale_down_ticks: 30,
            queue_stream_key: "usage:events".to_string(),
            queue_group: "usage_consumers".to_string(),
            queue_dlq_stream_key: "usage:events:dlq".to_string(),
            queue_stream_maxlen: 200_000,
            queue_payload_max_bytes: 1024 * 1024,
            queue_batch_size: 128,
            queue_block_ms: 500,
            queue_reclaim_idle_ms: 60_000,
            queue_reclaim_count: 128,
            queue_reclaim_interval_ms: 5_000,
            terminal_submission_max_in_flight: 1_024,
            terminal_enqueue_max_in_flight: 1_024,
            lifecycle_enqueue_max_in_flight: 512,
            lifecycle_enqueue_delay_ms: 1_000,
            retry_deferred_lifecycle_events: true,
            enqueue_retry_buffer_capacity: 131_072,
            enqueue_retry_workers: 8,
            enqueue_retry_initial_backoff_ms: 3_000,
            enqueue_retry_max_backoff_ms: 10_000,
        },
        frontdoor: GatewayFrontdoorArgs {
            environment: "development".to_string(),
            cors_origins: None,
            cors_allow_credentials: true,
        },
        rate_limit: GatewayRateLimitArgs {
            bucket_seconds: 60,
            key_ttl_seconds: 120,
            fail_open: false,
        },
        logging: GatewayLoggingArgs {
            log_format: GatewayLogFormatArg::Pretty,
            log_destination: GatewayLogDestinationArg::Stdout,
            log_dir: None,
            log_rotation: GatewayLogRotationArg::Daily,
            log_retention_days: 7,
            log_max_files: 30,
        },
    }
}

fn test_database(driver: DatabaseDriver, max_connections: u32) -> SqlDatabaseConfig {
    let url = match driver {
        DatabaseDriver::Postgres => "postgres://postgres:postgres@localhost/aether",
    };
    let max_connections = max_connections.max(1);
    SqlDatabaseConfig::new(
        driver,
        url,
        SqlPoolConfig {
            min_connections: 1,
            max_connections,
            ..SqlPoolConfig::default()
        },
    )
    .expect("test database config should build")
}
mod capacity;
mod configuration;
mod database;
mod http;
mod transfer;
