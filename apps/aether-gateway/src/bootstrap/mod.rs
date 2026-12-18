//! Process startup and shutdown. Keep CLI parsing, capacity sizing, and I/O in their own modules.

mod capacity;
mod cli;
mod commands;
mod data_config;
mod database;
mod http;
mod topology;
mod transfer_files;
mod usage_config;

#[cfg(test)]
mod tests;

use aether_data_runtime::DatabaseDriver;
use aether_gateway::{
    attach_static_frontend, build_router_with_state,
    prewarm_direct_h2c_sender_cache_from_env_for_startup, set_gateway_frontdoor_app_port, AppState,
};
use aether_gateway_frontdoor::{http_connection_limit, HttpConnectionBudget};
use aether_runtime_base::init_service_runtime;
use aether_runtime_state::{RuntimeSemaphoreConfig, RuntimeState};
use clap::Parser;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use capacity::{
    automatic_gateway_request_concurrency, soft_fd_limit, usage_database_config_for_role,
    usage_queue_request_concurrency_hint,
};
use cli::{Args, DataCommand, DeploymentTopologyArg, RuntimeBackendArg, VideoTaskTruthSourceArg};
use commands::run_data_command;
use database::{
    prepare_database_startup_requirements, run_explicit_backfills, run_explicit_migrations,
};
use http::{
    gateway_bind_addr, gateway_http2_max_concurrent_streams, gateway_listen_backlog,
    gateway_listener_shards, gateway_listeners, resolve_local_http_base_url, run_healthcheck,
    serve_gateway_router, validate_app_port, GatewayHttpLimits,
};
use topology::validate_deployment_topology;

const GATEWAY_TOKIO_WORKER_STACK_SIZE_BYTES: usize = 8 * 1024 * 1024;

pub(super) fn main() -> Result<(), Box<dyn std::error::Error>> {
    let _log_shutdown = aether_runtime_base::LogShutdownGuard::new();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(GATEWAY_TOKIO_WORKER_STACK_SIZE_BYTES)
        .build()?;
    let result = runtime.block_on(run());
    aether_usage_runtime::shutdown_usage_background_runtime(std::time::Duration::from_secs(5));
    result
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    if let Some(command) = args.command.as_ref() {
        init_service_runtime(args.runtime_config()?)?;
        // Data export/import can decrypt and persist sensitive credentials;
        // apply the same encryption-key policy as the normal gateway path
        // before touching the selected database.
        if matches!(command, DataCommand::Export(_) | DataCommand::Import(_)) {
            args.data.validate_encryption_key()?;
        }
        return run_data_command(command, &args.data).await;
    }
    if args.migrate {
        init_service_runtime(args.runtime_config()?)?;
        return run_explicit_migrations(&args).await;
    }
    if args.apply_backfills {
        init_service_runtime(args.runtime_config()?)?;
        return run_explicit_backfills(&args).await;
    }
    let app_port = validate_app_port(args.app_port)?;
    let bind_addr = gateway_bind_addr(app_port, args.loopback_only)?;
    set_gateway_frontdoor_app_port(app_port);
    if args.healthcheck {
        return run_healthcheck(app_port, args.healthcheck_timeout_ms).await;
    }
    init_service_runtime(args.runtime_config()?)?;
    let sql_database_config = args.data.effective_sql_database_config();
    let data_redis_url = args.data.effective_redis_url();
    let runtime_backend =
        args.effective_runtime_backend(sql_database_config.as_ref(), data_redis_url.as_deref());
    let runtime_redis_url = args.effective_runtime_redis_url(data_redis_url.as_deref());
    validate_deployment_topology(
        &args,
        sql_database_config.as_ref(),
        runtime_redis_url.as_deref(),
        runtime_backend,
    )?;
    args.data.validate_encryption_key()?;
    let data_config = args.data.to_config();
    let isolate_background_database = args.node_role.isolates_background_database();
    let background_database_config = if isolate_background_database {
        data_config.background_database_config()
    } else {
        None
    };
    let usage_database_is_isolated =
        isolate_background_database && background_database_config.is_some();
    let usage_database_config = usage_database_config_for_role(
        args.node_role,
        data_config.database(),
        background_database_config.as_ref(),
    );
    let request_concurrency_limit = args
        .max_in_flight_requests
        .filter(|limit| *limit > 0)
        .unwrap_or_else(automatic_gateway_request_concurrency);
    let websocket_connection_limit = args
        .max_websocket_connections
        .filter(|limit| *limit > 0)
        .unwrap_or(request_concurrency_limit);
    let http_connection_limit = http_connection_limit(
        args.max_http_connections,
        request_concurrency_limit,
        websocket_connection_limit,
        soft_fd_limit(),
    );
    let http_connection_budget = Arc::new(HttpConnectionBudget::new(http_connection_limit));
    let distributed_websocket_connection_limit = match args.distributed_websocket_connection_limit {
        Some(limit) if limit > 0 => Some(limit),
        Some(_) => None,
        None => args.distributed_request_limit.filter(|limit| *limit > 0),
    };
    let usage_queue_request_concurrency_hint = usage_queue_request_concurrency_hint(
        Some(request_concurrency_limit),
        args.distributed_request_limit,
    );
    let usage_queue_request_concurrency_hint_source =
        if args.max_in_flight_requests.is_some() || args.distributed_request_limit.is_some() {
            "explicit"
        } else {
            "auto"
        };
    let usage_queue_workers = args.usage.effective_queue_workers(
        args.node_role,
        Some(request_concurrency_limit),
        args.distributed_request_limit,
        usage_database_config,
        usage_database_is_isolated,
    );
    let usage_queue_worker_max_count = args.usage.effective_queue_worker_max_count(
        args.node_role,
        usage_database_config,
        usage_queue_workers,
        usage_database_is_isolated,
    );
    let usage_worker_record_concurrency_limit =
        args.usage.effective_worker_record_concurrency_limit(
            args.node_role,
            usage_database_config,
            usage_database_is_isolated,
        );
    let usage_config = args.usage.to_config(
        args.node_role,
        runtime_backend,
        usage_queue_workers,
        usage_queue_worker_max_count,
        usage_worker_record_concurrency_limit,
    );
    if (args.usage.queue_terminal_events && !usage_config.queue_terminal_events)
        || (args.usage.queue_lifecycle_events && !usage_config.queue_lifecycle_events)
    {
        warn!(
            node_role = args.node_role.as_str(),
            runtime_backend = runtime_backend.as_str(),
            "frontdoor has no local usage worker or shared queue, using direct usage persistence"
        );
    }
    let usage_blocking_stream_lanes = args.usage.runtime_state_blocking_stream_lanes(
        args.node_role,
        usage_database_config,
        usage_config.worker_max_count,
    );
    let runtime_state = Arc::new(
        RuntimeState::from_config(args.runtime_state_config(
            runtime_backend,
            data_redis_url.as_deref(),
            usage_blocking_stream_lanes,
        ))
        .await
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidInput, err.to_string()))?,
    );
    let rate_limit_config = if matches!(args.deployment_topology, DeploymentTopologyArg::MultiNode)
    {
        args.rate_limit.config().with_local_fallback(false)
    } else {
        args.rate_limit.config()
    };
    if args.data.configured_encryption_key_mismatch() {
        warn!(
            "AETHER_GATEWAY_DATA_ENCRYPTION_KEY differs from ENCRYPTION_KEY; aether-gateway will prefer the gateway-specific value"
        );
    }
    info!(
        event_name = "gateway_starting",
        log_type = "ops",
        bind = %bind_addr,
        app_port,
        environment = %args.frontdoor.environment,
        deployment_topology = args.deployment_topology.as_str(),
        node_role = args.node_role.as_str(),
        runtime_backend = runtime_backend.as_str(),
        usage_queue_workers = usage_config.worker_count,
        usage_queue_worker_autoscale_enabled = usage_config.worker_autoscale_enabled,
        usage_queue_worker_max_count = usage_config.worker_max_count,
        usage_worker_record_concurrency_limit = usage_config
            .worker_record_concurrency_limit
            .unwrap_or_default(),
        usage_queue_request_concurrency_hint =
            usage_queue_request_concurrency_hint.unwrap_or_default(),
        usage_queue_request_concurrency_hint_source,
        frontdoor_mode = "compatibility_frontdoor",
        log_format = ?args.logging.log_format,
        log_destination = args.logging.log_destination.as_str(),
        video_task_truth_source_mode = ?args.video_task_truth_source_mode,
        "aether-gateway starting"
    );
    debug!(
        event_name = "gateway_startup_config",
        log_type = "ops",
        log_dir = args.logging.log_dir.as_deref().unwrap_or("-"),
        log_rotation = args.logging.log_rotation.as_str(),
        log_retention_days = args.logging.log_retention_days,
        log_max_files = args.logging.log_max_files,
        static_dir = args.static_dir.as_deref().unwrap_or("-"),
        cors_origins = args.frontdoor.cors_origins.as_deref().unwrap_or("-"),
        cors_allow_credentials = args.frontdoor.cors_allow_credentials,
        frontdoor_rpm_bucket_seconds = args.rate_limit.bucket_seconds,
        frontdoor_rpm_key_ttl_seconds = args.rate_limit.key_ttl_seconds,
        frontdoor_rpm_fail_open = args.rate_limit.fail_open,
        frontdoor_rpm_allow_local_fallback = rate_limit_config.allow_local_fallback(),
        video_task_poller_interval_ms = args.video_task_poller_interval_ms,
        video_task_poller_batch_size = args.video_task_poller_batch_size,
        video_task_store_path = args.video_task_store_path.as_deref().unwrap_or("-"),
        usage_queue_workers = usage_config.worker_count,
        usage_queue_workers_source = if args.usage.queue_workers.is_some() {
            "explicit"
        } else {
            "auto"
        },
        usage_queue_worker_autoscale_enabled = usage_config.worker_autoscale_enabled,
        usage_queue_worker_max_count = usage_config.worker_max_count,
        usage_worker_record_concurrency_limit = usage_config
            .worker_record_concurrency_limit
            .unwrap_or_default(),
        usage_queue_request_concurrency_hint =
            usage_queue_request_concurrency_hint.unwrap_or_default(),
        usage_queue_request_concurrency_hint_source,
        max_in_flight_requests = request_concurrency_limit,
        max_in_flight_requests_source = if args.max_in_flight_requests.is_some() {
            "explicit"
        } else {
            "auto"
        },
        distributed_request_limit = args.distributed_request_limit.unwrap_or_default(),
        max_websocket_connections = websocket_connection_limit,
        max_websocket_connections_source = if args.max_websocket_connections.is_some() {
            "explicit"
        } else {
            "request_concurrency_fallback"
        },
        distributed_websocket_connection_limit =
            distributed_websocket_connection_limit.unwrap_or_default(),
        distributed_request_redis_configured = args
            .distributed_request_redis_url
            .as_deref()
            .or(runtime_redis_url.as_deref())
            .is_some(),
        data_database_configured = sql_database_config.is_some(),
        data_database_driver = sql_database_config
            .as_ref()
            .map(|database| database.driver.as_str())
            .unwrap_or("-"),
        data_database_pool_min_connections = sql_database_config
            .as_ref()
            .map(|database| database.pool.min_connections)
            .unwrap_or_default(),
        data_database_pool_max_connections = sql_database_config
            .as_ref()
            .map(|database| database.pool.max_connections)
            .unwrap_or_default(),
        data_postgres_configured = sql_database_config
            .as_ref()
            .is_some_and(|database| database.driver == DatabaseDriver::Postgres),
        runtime_redis_configured = matches!(runtime_backend, RuntimeBackendArg::Redis),
        data_redis_url_supplied = data_redis_url.is_some(),
        data_has_encryption_key = data_config.encryption_key().is_some(),
        data_postgres_require_ssl = args.data.postgres_require_ssl,
        "aether-gateway startup configuration"
    );

    let mut state = AppState::new()?
        .with_runtime_state(runtime_state)
        .with_data_config_and_background_isolation(data_config, isolate_background_database)?
        .with_usage_runtime_config(usage_config)?
        .with_video_task_truth_source_mode(args.video_task_truth_source_mode.into());
    if let Some(cors_config) = args.frontdoor.cors_config() {
        state = state.with_frontdoor_cors_config(cors_config);
    }
    state = state.with_frontdoor_user_rpm_config(rate_limit_config);
    if matches!(
        args.video_task_truth_source_mode,
        VideoTaskTruthSourceArg::RustAuthoritative
    ) {
        state = state.with_video_task_poller_config(
            std::time::Duration::from_millis(args.video_task_poller_interval_ms.max(1)),
            args.video_task_poller_batch_size.max(1),
        );
    }
    if let Some(path) = args
        .video_task_store_path
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        state = state.with_video_task_store_path(path)?;
    }
    state = state
        .with_request_concurrency_limit(request_concurrency_limit)
        .with_websocket_connection_limit(websocket_connection_limit)
        .with_http_connection_budget(Arc::clone(&http_connection_budget));
    if let Some(limit) = args.distributed_request_limit.filter(|limit| *limit > 0) {
        let distributed_gate = state
            .runtime_state()
            .semaphore(
                "gateway_requests_distributed",
                limit,
                RuntimeSemaphoreConfig {
                    lease_ttl_ms: args.distributed_request_lease_ttl_ms.max(1),
                    renew_interval_ms: args.distributed_request_renew_interval_ms.max(1),
                    command_timeout_ms: Some(args.distributed_request_command_timeout_ms.max(1)),
                },
            )
            .map_err(|err| {
                std::io::Error::new(std::io::ErrorKind::InvalidInput, err.to_string())
            })?;
        state = state.with_distributed_request_concurrency_gate(distributed_gate);
    }
    if let Some(limit) = distributed_websocket_connection_limit {
        let distributed_gate = state
            .runtime_state()
            .semaphore(
                "gateway_websocket_connections_distributed",
                limit,
                RuntimeSemaphoreConfig {
                    lease_ttl_ms: args.distributed_request_lease_ttl_ms.max(1),
                    renew_interval_ms: args.distributed_request_renew_interval_ms.max(1),
                    command_timeout_ms: Some(args.distributed_request_command_timeout_ms.max(1)),
                },
            )
            .map_err(|err| {
                std::io::Error::new(std::io::ErrorKind::InvalidInput, err.to_string())
            })?;
        state = state.with_distributed_websocket_connection_gate(distributed_gate);
    }
    if matches!(args.deployment_topology, DeploymentTopologyArg::MultiNode)
        && !state.has_usage_data_writer()
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "usage persistence requires a configured shared SQL data backend; set AETHER_DATABASE_DRIVER and AETHER_DATABASE_URL before starting aether-gateway",
        )
        .into());
    }
    if matches!(args.deployment_topology, DeploymentTopologyArg::SingleNode)
        && !state.has_usage_data_writer()
    {
        warn!(
            "usage persistence backend is not configured; single-node local-only mode will run without durable usage records"
        );
    }
    info!(
        has_data_backends = state.has_data_backends(),
        has_video_task_data_reader = state.has_video_task_data_reader(),
        has_usage_data_writer = state.has_usage_data_writer(),
        has_usage_worker_backend = state.has_usage_worker_backend(),
        control_api_configured = true,
        execution_runtime_configured = state.execution_runtime_configured(),
        "aether-gateway data layer configured"
    );
    prepare_database_startup_requirements(&state, args.effective_database_mode()).await?;
    state.warm_database_pools().await?;
    let reset_stale_proxy_nodes = state.reset_stale_proxy_node_tunnel_statuses().await?;
    if reset_stale_proxy_nodes > 0 {
        info!(
            reset_stale_proxy_nodes,
            "reset stale tunnel-connected proxy nodes on startup"
        );
    }
    state.bootstrap_admin_from_env().await?;
    match state.ensure_system_default_routing_group().await {
        Ok(Some(group)) => {
            info!(
                group_id = %group.id,
                group_name = %group.name,
                "created system default routing group from routing strategy defaults"
            );
        }
        Ok(None) => {}
        Err(err) => return Err(err.into()),
    }
    match state.prewarm_chat_pii_redaction_runtime_config().await {
        Ok(enabled) => {
            info!(
                chat_pii_redaction_enabled = enabled,
                "prewarmed chat pii redaction runtime config"
            );
        }
        Err(err) => {
            warn!(
                error = %err,
                "failed to prewarm chat pii redaction runtime config"
            );
        }
    }
    for (client, result) in state.prewarm_client_profiles().await {
        match result {
            Ok(version) => info!(client, version = %version, "prewarmed client profile"),
            Err(error) => warn!(client, error = %error,
                "client profile refresh failed; built-in or cached profile remains active"),
        }
    }
    // All roles synchronize local snapshots, not just the singleton owner.
    // Keep the guard alive until main exits so shutdown cancels the task.
    let _client_profile_cache_sync = state.spawn_client_profile_cache_sync();
    match prewarm_direct_h2c_sender_cache_from_env_for_startup().await {
        Ok(Some(report)) => {
            if report.failed_targets > 0 {
                warn!(
                    requested_urls = report.requested_urls,
                    unique_targets = report.unique_targets,
                    warmed_targets = report.warmed_targets,
                    failed_targets = report.failed_targets,
                    ready_required = report.ready_required,
                    first_error = ?report.first_error,
                    "direct h2c sender cache prewarm completed with failures"
                );
            } else {
                info!(
                    requested_urls = report.requested_urls,
                    unique_targets = report.unique_targets,
                    warmed_targets = report.warmed_targets,
                    ready_required = report.ready_required,
                    "direct h2c sender cache prewarmed"
                );
            }
        }
        Ok(None) => {}
        Err(err) => {
            return Err(std::io::Error::other(err).into());
        }
    }

    let background_tasks = if args.node_role.spawns_background_tasks() {
        Some(state.spawn_background_tasks())
    } else {
        info!(
            node_role = args.node_role.as_str(),
            "background workers disabled for this node role"
        );
        None
    };
    if state.prewarm_metric_snapshot().await {
        info!("gateway metric snapshot prewarmed");
    } else {
        warn!(
            "gateway metric snapshot prewarm did not complete; continuing with fail-open metrics"
        );
    }
    let listen_backlog = gateway_listen_backlog(args.listen_backlog);
    let listener_shards = gateway_listener_shards(args.listener_shards);
    let listeners = gateway_listeners(bind_addr, listen_backlog, listener_shards)?;
    let public_base_url = resolve_local_http_base_url(app_port)?;
    let frontdoor_health_url = format!("{public_base_url}/_gateway/health");
    let shutdown_state = state.clone();
    let api_router = build_router_with_state(state);

    // Compose the final router: API routes + optional static file serving.
    let router = if let Some(ref static_dir) = args.static_dir {
        use tower_http::compression::CompressionLayer;
        info!(static_dir = %static_dir, "serving frontend static files");

        attach_static_frontend(api_router, static_dir).layer(CompressionLayer::new())
    } else {
        api_router
    };

    info!(
        event_name = "gateway_ready",
        log_type = "ops",
        bind = %bind_addr,
        app_port,
        listen_backlog,
        listener_shards,
        max_http_connections = http_connection_limit,
        http2_max_concurrent_streams = gateway_http2_max_concurrent_streams(args.http2_max_concurrent_streams),
        public_url = %public_base_url,
        healthcheck_url = %frontdoor_health_url,
        legacy_route_policy = "fail_closed",
        "aether-gateway ready"
    );

    let shutdown = CancellationToken::new();
    let serve_result = {
        let server = serve_gateway_router(
            listeners,
            router,
            Arc::clone(&http_connection_budget),
            GatewayHttpLimits {
                http2_max_concurrent_streams: args.http2_max_concurrent_streams,
                http_header_read_timeout_ms: args.http_header_read_timeout_ms,
                http_header_max_bytes: args.http_header_max_bytes,
                http_max_headers: args.http_max_headers,
            },
            shutdown.clone(),
        );
        tokio::pin!(server);
        tokio::select! {
            result = &mut server => result,
            signal = aether_runtime_base::wait_for_shutdown_signal() => {
                signal?;
                info!("shutdown signal received, draining gateway requests");
                shutdown.cancel();
                match tokio::time::timeout(
                    std::time::Duration::from_millis(args.http_shutdown_timeout_ms),
                    &mut server,
                ).await {
                    Ok(result) => result,
                    Err(_) => {
                        warn!(
                            event_name = "gateway_http_shutdown_deadline",
                            connections = http_connection_budget.snapshot().in_flight,
                            "HTTP drain deadline reached; closing remaining sockets"
                        );
                        http_connection_budget.force_close();
                        match tokio::time::timeout(std::time::Duration::from_secs(5), &mut server).await {
                            Ok(result) => result,
                            Err(_) => Err(std::io::Error::new(std::io::ErrorKind::TimedOut,
                                "gateway connection tasks did not stop after forced close").into()),
                        }
                    }
                }
            }
        }
    };
    let usage_result = shutdown_state
        .shutdown_usage_runtime(std::time::Duration::from_millis(
            args.usage_shutdown_timeout_ms,
        ))
        .await;
    if let Some(background_tasks) = background_tasks {
        background_tasks.shutdown().await;
    }
    serve_result?;
    usage_result?;
    info!(
        event_name = "gateway_shutdown_complete",
        "gateway local persistence drained"
    );
    Ok(())
}
