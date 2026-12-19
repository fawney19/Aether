use super::*;

#[test]
fn explicit_migrate_runtime_config_enables_data_logs() {
    let mut args = test_args();
    args.migrate = true;
    let config = args.runtime_config().expect("runtime config should build");
    assert_eq!(
        config.default_log_filter,
        "aether_gateway=info,aether_data_runtime=info"
    );
}

#[test]
fn normal_runtime_config_includes_database_lifecycle_logs() {
    let config = test_args()
        .runtime_config()
        .expect("runtime config should build");
    assert_eq!(config.service_name, "aether-gateway");
    assert_eq!(config.observability.metrics_namespace, "aether_gateway");
    assert_eq!(
        config.default_log_filter,
        "aether_gateway=info,aether_data_runtime=info"
    );
}

#[test]
fn apply_backfills_runtime_config_enables_data_logs() {
    let mut args = test_args();
    args.apply_backfills = true;
    let config = args.runtime_config().expect("runtime config should build");
    assert_eq!(
        config.default_log_filter,
        "aether_gateway=info,aether_data_runtime=info"
    );
}

#[test]
fn auto_prepare_database_runtime_config_enables_data_logs() {
    let mut args = test_args();
    args.auto_prepare_database = Some(true);
    let config = args.runtime_config().expect("runtime config should build");
    assert_eq!(
        config.default_log_filter,
        "aether_gateway=info,aether_data_runtime=info"
    );
}

#[test]
fn database_mode_defaults_to_auto_and_preserves_legacy_false() {
    assert_eq!(resolve_database_mode(None, None), DatabaseModeArg::Auto);
    assert_eq!(
        resolve_database_mode(None, Some(false)),
        DatabaseModeArg::VerifyOnly
    );
    assert_eq!(
        resolve_database_mode(Some(DatabaseModeArg::Auto), Some(false)),
        DatabaseModeArg::Auto
    );
}

#[test]
fn parses_database_commands_and_verify_only_mode() {
    let status =
        Args::try_parse_from(["aether-gateway", "db", "status"]).expect("db status should parse");
    assert!(matches!(
        status.command,
        Some(DataCommand::Db(args))
            if matches!(args.command, DatabaseCommand::Status)
    ));

    let verify_only = Args::try_parse_from(["aether-gateway", "--database-mode", "verify-only"])
        .expect("verify-only mode should parse");
    assert_eq!(
        verify_only.effective_database_mode(),
        DatabaseModeArg::VerifyOnly
    );

    let legacy_false = Args::try_parse_from(["aether-gateway", "--auto-prepare-database=false"])
        .expect("legacy false setting should parse");
    assert_eq!(
        legacy_false.effective_database_mode(),
        DatabaseModeArg::VerifyOnly
    );

    let prepare =
        Args::try_parse_from(["aether-gateway", "db", "prepare"]).expect("db prepare should parse");
    assert!(matches!(
        prepare.command,
        Some(DataCommand::Db(args))
            if matches!(args.command, DatabaseCommand::Prepare)
    ));
}

#[test]
fn database_arguments_are_global_for_database_commands() {
    let before = Args::try_parse_from([
        "aether-gateway",
        "--database-driver",
        "postgres",
        "--database-url",
        "postgres://localhost/before",
        "db",
        "status",
    ])
    .expect("database arguments before db should parse");
    assert_eq!(
        before.data.database_url.as_deref(),
        Some("postgres://localhost/before")
    );

    let after = Args::try_parse_from([
        "aether-gateway",
        "db",
        "prepare",
        "--database-driver",
        "postgres",
        "--database-url",
        "postgres://localhost/after",
    ])
    .expect("database arguments after db prepare should parse");
    assert_eq!(
        after.data.database_url.as_deref(),
        Some("postgres://localhost/after")
    );
}

#[test]
fn postgres_legacy_url_keeps_precedence_over_generic_database_url() {
    let url = crate::bootstrap::data_config::resolve_database_url(
        Some(DatabaseDriver::Postgres),
        None,
        Some("postgres://legacy/aether".to_string()),
        Some("postgres://generic/aether".to_string()),
    );

    assert_eq!(url.as_deref(), Some("postgres://legacy/aether"));
}

#[test]
fn memory_runtime_data_config_keeps_redis_out_of_data_layer() {
    let mut args = test_args();
    args.data.database_driver = Some(DatabaseDriverArg::Postgres);
    args.data.database_url = Some("postgres://localhost/aether".to_string());
    args.data.redis_url = Some("redis://127.0.0.1/0".to_string());

    let config = args.data.to_config();

    assert_eq!(
        config
            .database()
            .expect("database should be configured")
            .driver,
        DatabaseDriver::Postgres
    );
}

#[test]
fn gateway_data_encryption_key_rejects_weak_and_published_values() {
    assert!(validate_gateway_data_encryption_key(None).is_ok());
    assert!(validate_gateway_data_encryption_key(Some("0123456789abcdef0123456789abcdef")).is_ok());

    for insecure in [
        "short-secret",
        "change-this-to-another-secure-random-string",
        "change-this-to-a-secure-random-string",
        "dev-encryption-key-do-not-use-in-production",
    ] {
        assert!(
            validate_gateway_data_encryption_key(Some(insecure)).is_err(),
            "accepted insecure key: {insecure}"
        );
    }
}

#[test]
fn redis_runtime_config_owns_redis_connection() {
    let mut args = test_args();
    args.data.database_driver = Some(DatabaseDriverArg::Postgres);
    args.data.database_url = Some("postgres://postgres:postgres@localhost/aether".to_string());
    args.data.redis_url = Some("redis://127.0.0.1/0".to_string());

    let config = args.runtime_state_config(
        RuntimeBackendArg::Redis,
        args.data.effective_redis_url().as_deref(),
        Some(7),
    );

    assert_eq!(config.blocking_stream_lanes, Some(7));
    assert_eq!(
        config
            .redis
            .as_ref()
            .expect("redis should be configured for runtime state")
            .url,
        "redis://127.0.0.1/0"
    );
}

#[test]
fn redis_url_defaults_to_redis_runtime_backend_for_server_database() {
    let args = test_args();
    let database = SqlDatabaseConfig::new(
        DatabaseDriver::Postgres,
        "postgres://postgres:postgres@localhost/aether".to_string(),
        SqlPoolConfig::default(),
    )
    .expect("postgres config should build");

    assert_eq!(
        args.effective_runtime_backend(Some(&database), Some("redis://127.0.0.1/0")),
        RuntimeBackendArg::Redis
    );
}

#[test]
fn multi_node_rejects_memory_runtime_backend() {
    let mut args = test_args();
    args.deployment_topology = DeploymentTopologyArg::MultiNode;
    args.node_role = NodeRoleArg::Frontdoor;
    let database = SqlDatabaseConfig::new(
        DatabaseDriver::Postgres,
        "postgres://postgres:postgres@localhost/aether".to_string(),
        SqlPoolConfig::default(),
    )
    .expect("postgres config should build");

    let error = crate::bootstrap::topology::validate_deployment_topology(
        &args,
        Some(&database),
        Some("redis://127.0.0.1/0"),
        RuntimeBackendArg::Memory,
    )
    .expect_err("multi-node memory runtime should be rejected");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(error.to_string().contains("AETHER_RUNTIME_BACKEND=memory"));
}

#[test]
fn multi_node_rejects_missing_redis_runtime_backend() {
    let mut args = test_args();
    args.deployment_topology = DeploymentTopologyArg::MultiNode;
    args.node_role = NodeRoleArg::Frontdoor;
    let database = SqlDatabaseConfig::new(
        DatabaseDriver::Postgres,
        "postgres://postgres:postgres@localhost/aether".to_string(),
        SqlPoolConfig::default(),
    )
    .expect("postgres config should build");

    let error = crate::bootstrap::topology::validate_deployment_topology(
        &args,
        Some(&database),
        None,
        RuntimeBackendArg::Redis,
    )
    .expect_err("multi-node should require redis");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(error.to_string().contains("REDIS_URL"));
}
