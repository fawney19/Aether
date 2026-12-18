use super::*;

#[test]
fn auto_gateway_request_concurrency_scales_and_clamps() {
    assert_eq!(
        automatic_gateway_request_concurrency_for_parallelism(1),
        1_024
    );
    assert_eq!(
        automatic_gateway_request_concurrency_for_parallelism(4),
        4_096
    );
    assert_eq!(
        automatic_gateway_request_concurrency_for_parallelism(64),
        65_536
    );
}

#[test]
fn auto_gateway_request_concurrency_respects_fd_budget() {
    assert_eq!(
        automatic_gateway_request_concurrency_for_capacity(64, Some(16_384)),
        8_064
    );
    assert_eq!(
        automatic_gateway_request_concurrency_for_capacity(64, Some(1_024)),
        384
    );
    assert_eq!(
        automatic_gateway_request_concurrency_for_capacity(64, None),
        65_536
    );
}

#[test]
fn gateway_data_pool_auto_sizes_server_databases_from_runtime_cpu() {
    let mut args = test_args();
    args.data.database_driver = Some(DatabaseDriverArg::Postgres);
    args.data.database_url = Some("postgres://postgres:postgres@localhost/aether".to_string());

    let database = args
        .data
        .effective_sql_database_config()
        .expect("postgres database config should build");
    let auto = automatic_sql_pool_config(DatabaseDriver::Postgres);

    assert_eq!(database.driver, DatabaseDriver::Postgres);
    assert_eq!(database.pool.min_connections, auto.min_connections);
    assert_eq!(database.pool.max_connections, auto.max_connections);
}

#[test]
fn gateway_data_pool_cpu_sizing_examples() {
    let two_cpu = automatic_sql_pool_config_for_parallelism(DatabaseDriver::Postgres, 2);
    assert_eq!(two_cpu.min_connections, 4);
    assert_eq!(two_cpu.max_connections, 32);

    let four_cpu = automatic_sql_pool_config_for_parallelism(DatabaseDriver::Postgres, 4);
    assert_eq!(four_cpu.min_connections, 4);
    assert_eq!(four_cpu.max_connections, 32);

    let eight_cpu = automatic_sql_pool_config_for_parallelism(DatabaseDriver::Postgres, 8);
    assert_eq!(eight_cpu.min_connections, 8);
    assert_eq!(eight_cpu.max_connections, 32);

    let sixteen_cpu = automatic_sql_pool_config_for_parallelism(DatabaseDriver::Postgres, 16);
    assert_eq!(sixteen_cpu.min_connections, 16);
    assert_eq!(sixteen_cpu.max_connections, 64);

    let many_cpu = automatic_sql_pool_config_for_parallelism(DatabaseDriver::Postgres, 32);
    assert_eq!(many_cpu.min_connections, 16);
    assert_eq!(many_cpu.max_connections, 100);
}

#[test]
fn gateway_database_pool_isolation_and_usage_capacity_follow_role() {
    assert!(NodeRoleArg::All.isolates_background_database());
    assert!(!NodeRoleArg::Frontdoor.isolates_background_database());
    assert!(!NodeRoleArg::Background.isolates_background_database());

    let database = test_database(DatabaseDriver::Postgres, 20);
    let isolated_background = test_database(DatabaseDriver::Postgres, 4);
    assert_eq!(
        usage_database_config_for_role(
            NodeRoleArg::All,
            Some(&database),
            Some(&isolated_background),
        )
        .expect("all-role usage database")
        .pool
        .max_connections,
        4
    );
    for role in [NodeRoleArg::Frontdoor, NodeRoleArg::Background] {
        assert_eq!(
            usage_database_config_for_role(role, Some(&database), Some(&isolated_background),)
                .expect("single-pool role usage database")
                .pool
                .max_connections,
            20
        );
    }
}

#[test]
fn gateway_usage_queue_payload_limit_preserves_cli_override_and_rejects_zero() {
    let command = <Args as clap::CommandFactory>::command();
    let argument = command
        .get_arguments()
        .find(|argument| argument.get_id() == "queue_payload_max_bytes")
        .expect("usage payload argument must be registered");
    assert_eq!(
        argument.get_env(),
        Some(std::ffi::OsStr::new(
            "AETHER_GATEWAY_USAGE_QUEUE_PAYLOAD_MAX_BYTES"
        ))
    );
    assert_eq!(argument.get_default_values()[0].to_str(), Some("1048576"));
    let args = Args::try_parse_from(["aether-gateway", "--queue-payload-max-bytes", "32768"])
        .expect("explicit usage payload limit should parse");
    let config = args
        .usage
        .to_config(args.node_role, RuntimeBackendArg::Memory, 4, 8, Some(4));
    assert_eq!(config.queue_payload_max_bytes, 32_768);
    assert!(config.validate().is_ok());

    let mut args = test_args();
    assert_eq!(
        args.usage
            .to_config(args.node_role, RuntimeBackendArg::Memory, 4, 8, Some(4))
            .queue_payload_max_bytes,
        1024 * 1024
    );
    args.usage.queue_payload_max_bytes = 0;
    let config = args
        .usage
        .to_config(args.node_role, RuntimeBackendArg::Memory, 4, 8, Some(4));
    assert_eq!(config.queue_payload_max_bytes, 0);
    assert!(config.validate().is_err());
}

#[test]
fn frontdoor_memory_persists_usage_without_an_unconsumed_queue() {
    let mut args = test_args();
    args.node_role = NodeRoleArg::Frontdoor;
    args.runtime_backend = Some(RuntimeBackendArg::Auto);
    let backend = args.effective_runtime_backend(None, None);
    assert_eq!(backend, RuntimeBackendArg::Memory);
    let config = args.usage.to_config(args.node_role, backend, 1, 1, Some(4));
    assert!(config.validate().is_ok());
    assert!(config.enabled);
    assert!(!config.queue_terminal_events);
    assert!(!config.queue_lifecycle_events);
}

#[test]
fn shared_or_locally_consumed_usage_queues_preserve_each_event_setting() {
    let mut args = test_args();
    for (role, backend) in [
        (NodeRoleArg::All, RuntimeBackendArg::Memory),
        (NodeRoleArg::Background, RuntimeBackendArg::Memory),
        (NodeRoleArg::Frontdoor, RuntimeBackendArg::Redis),
        (NodeRoleArg::Background, RuntimeBackendArg::Redis),
        (NodeRoleArg::All, RuntimeBackendArg::Redis),
    ] {
        for terminal in [false, true] {
            for lifecycle in [false, true] {
                args.usage.queue_terminal_events = terminal;
                args.usage.queue_lifecycle_events = lifecycle;
                let config = args.usage.to_config(role, backend, 2, 4, Some(4));
                assert_eq!(config.queue_terminal_events, terminal);
                assert_eq!(config.queue_lifecycle_events, lifecycle);
            }
        }
    }
}

#[test]
fn gateway_usage_queue_workers_manual_override_wins_and_is_capped() {
    let mut args = test_args();
    args.usage.queue_workers = Some(72);
    let database = test_database(DatabaseDriver::Postgres, 100);

    let workers = args.usage.effective_queue_workers(
        NodeRoleArg::All,
        Some(10_000),
        None,
        Some(&database),
        false,
    );

    assert_eq!(workers, 64);
    assert_eq!(
        args.usage
            .to_config(
                args.node_role,
                RuntimeBackendArg::Memory,
                workers,
                64,
                Some(8)
            )
            .worker_count,
        64
    );
}

#[test]
fn gateway_usage_queue_workers_auto_uses_cpu_default_without_concurrency_hint() {
    let database = test_database(DatabaseDriver::Postgres, 100);

    let workers = automatic_usage_queue_workers_for_parallelism(
        4,
        NodeRoleArg::All,
        None,
        None,
        Some(&database),
        false,
    );

    assert_eq!(workers, 4);
}

#[test]
fn gateway_usage_queue_worker_autoscale_max_uses_database_cap() {
    let mut args = test_args();
    args.usage.queue_workers = None;
    let database = test_database(DatabaseDriver::Postgres, 40);

    let workers = args.usage.effective_queue_workers(
        args.node_role,
        Some(1_024),
        None,
        Some(&database),
        false,
    );
    let max_workers = args.usage.effective_queue_worker_max_count(
        args.node_role,
        Some(&database),
        workers,
        false,
    );

    assert_eq!(workers, 8);
    assert_eq!(max_workers, 10);
}

#[test]
fn gateway_usage_queue_worker_autoscale_max_respects_explicit_override() {
    let mut args = test_args();
    args.usage.queue_workers = None;
    args.usage.queue_worker_max_count = Some(32);
    let database = test_database(DatabaseDriver::Postgres, 200);

    let workers = args.usage.effective_queue_workers(
        args.node_role,
        Some(1_024),
        None,
        Some(&database),
        false,
    );
    let max_workers = args.usage.effective_queue_worker_max_count(
        args.node_role,
        Some(&database),
        workers,
        false,
    );

    assert_eq!(workers, 8);
    assert_eq!(max_workers, 32);
}

#[test]
fn gateway_usage_worker_record_concurrency_defaults_to_pool_reserve_share() {
    let args = test_args();
    let database = test_database(DatabaseDriver::Postgres, 64);

    assert_eq!(
        args.usage.effective_worker_record_concurrency_limit(
            NodeRoleArg::All,
            Some(&database),
            false,
        ),
        Some(8)
    );
    assert_eq!(
        args.usage.effective_worker_record_concurrency_limit(
            NodeRoleArg::Background,
            Some(&database),
            false,
        ),
        Some(16)
    );
}

#[test]
fn gateway_usage_isolated_database_uses_dedicated_capacity_once() {
    let mut args = test_args();
    args.usage.queue_workers = None;
    let database = test_database(DatabaseDriver::Postgres, 64);
    let isolated_background = test_database(DatabaseDriver::Postgres, 8);
    let usage_database = usage_database_config_for_role(
        NodeRoleArg::All,
        Some(&database),
        Some(&isolated_background),
    )
    .expect("isolated usage database");

    let workers = args.usage.effective_queue_workers(
        NodeRoleArg::All,
        Some(5_000),
        None,
        Some(usage_database),
        true,
    );
    let max_workers = args.usage.effective_queue_worker_max_count(
        NodeRoleArg::All,
        Some(usage_database),
        workers,
        true,
    );

    assert_eq!(usage_database.pool.max_connections, 8);
    assert_eq!(workers, 7);
    assert_eq!(max_workers, 7);
    assert_eq!(
        args.usage.effective_worker_record_concurrency_limit(
            NodeRoleArg::All,
            Some(usage_database),
            true,
        ),
        Some(7)
    );
}

#[test]
fn gateway_usage_worker_record_concurrency_can_be_explicitly_disabled() {
    let mut args = test_args();
    args.usage.worker_record_concurrency_limit = Some(0);
    let database = test_database(DatabaseDriver::Postgres, 64);

    assert_eq!(
        args.usage.effective_worker_record_concurrency_limit(
            NodeRoleArg::All,
            Some(&database),
            false,
        ),
        None
    );
}

#[test]
fn gateway_usage_queue_blocking_stream_lanes_only_expand_when_worker_can_spawn() {
    let database = test_database(DatabaseDriver::Postgres, 100);
    let args = test_args();

    assert_eq!(
        args.usage
            .runtime_state_blocking_stream_lanes(NodeRoleArg::All, Some(&database), 10,),
        Some(10)
    );
    assert_eq!(
        args.usage
            .runtime_state_blocking_stream_lanes(NodeRoleArg::Frontdoor, Some(&database), 10,),
        None
    );
    assert_eq!(
        args.usage
            .runtime_state_blocking_stream_lanes(NodeRoleArg::All, None, 10),
        None
    );

    let mut disabled_queue_args = args;
    disabled_queue_args.usage.queue_terminal_events = false;
    disabled_queue_args.usage.queue_lifecycle_events = false;
    assert_eq!(
        disabled_queue_args
            .usage
            .runtime_state_blocking_stream_lanes(NodeRoleArg::All, Some(&database), 10,),
        None
    );
}

#[test]
fn gateway_usage_queue_workers_auto_scales_from_request_concurrency() {
    let database = test_database(DatabaseDriver::Postgres, 100);

    let workers = automatic_usage_queue_workers_for_parallelism(
        8,
        NodeRoleArg::All,
        Some(1_536),
        None,
        Some(&database),
        false,
    );

    assert_eq!(workers, 12);
}

#[test]
fn gateway_usage_queue_workers_auto_respects_effective_request_limit() {
    let database = test_database(DatabaseDriver::Postgres, 100);

    let workers = automatic_usage_queue_workers_for_parallelism(
        8,
        NodeRoleArg::All,
        Some(2_048),
        Some(256),
        Some(&database),
        false,
    );

    assert_eq!(workers, 2);
}

#[test]
fn gateway_usage_queue_workers_auto_is_capped_by_database_pool() {
    let database = test_database(DatabaseDriver::Postgres, 20);

    let workers = automatic_usage_queue_workers_for_parallelism(
        16,
        NodeRoleArg::All,
        Some(5_000),
        None,
        Some(&database),
        false,
    );

    assert_eq!(workers, 5);
}

#[test]
fn gateway_usage_queue_workers_auto_gives_background_nodes_more_pool_budget() {
    let database = test_database(DatabaseDriver::Postgres, 20);

    let workers = automatic_usage_queue_workers_for_parallelism(
        16,
        NodeRoleArg::Background,
        Some(5_000),
        None,
        Some(&database),
        false,
    );

    assert_eq!(workers, 10);
}

#[test]
fn gateway_data_pool_explicit_values_override_auto_sizing() {
    let mut args = test_args();
    args.data.database_driver = Some(DatabaseDriverArg::Postgres);
    args.data.database_url = Some("postgres://localhost/aether".to_string());
    args.data.postgres_min_connections = Some(2);
    args.data.postgres_max_connections = Some(8);
    args.data.postgres_acquire_timeout_ms = Some(2_000);

    let database = args
        .data
        .effective_sql_database_config()
        .expect("postgres database config should build");

    assert_eq!(database.pool.min_connections, 2);
    assert_eq!(database.pool.max_connections, 8);
    assert_eq!(database.pool.acquire_timeout_ms, 2_000);
}

#[test]
fn gateway_data_pool_partial_max_override_clamps_auto_minimum() {
    let mut args = test_args();
    args.data.database_driver = Some(DatabaseDriverArg::Postgres);
    args.data.database_url = Some("postgres://postgres:postgres@localhost/aether".to_string());
    args.data.postgres_max_connections = Some(2);

    let database = args
        .data
        .effective_sql_database_config()
        .expect("postgres database config should build");

    assert_eq!(database.pool.min_connections, 2);
    assert_eq!(database.pool.max_connections, 2);
}

#[test]
fn gateway_data_pool_partial_min_override_raises_auto_maximum() {
    let mut args = test_args();
    args.data.database_driver = Some(DatabaseDriverArg::Postgres);
    args.data.database_url = Some("postgres://postgres:postgres@localhost/aether".to_string());
    args.data.postgres_min_connections = Some(128);

    let database = args
        .data
        .effective_sql_database_config()
        .expect("postgres database config should build");

    assert_eq!(database.pool.min_connections, 128);
    assert_eq!(database.pool.max_connections, 128);
}
