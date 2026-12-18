use super::{GatewayDataConfig, PostgresPoolConfig};
use aether_data_runtime::{DatabaseDriver, SqlDatabaseConfig, SqlPoolConfig};

#[test]
fn runtime_pool_split_preserves_total_connection_budget() {
    let config = GatewayDataConfig::from_database_config(
        SqlDatabaseConfig::new(
            DatabaseDriver::Postgres,
            "postgres://localhost/aether",
            SqlPoolConfig {
                min_connections: 4,
                max_connections: 20,
                ..SqlPoolConfig::default()
            },
        )
        .expect("database config should be valid"),
    );

    let (foreground, background) = config.split_runtime_pools_with_background_max(Some(4));
    let foreground = foreground.database().expect("foreground database");
    let background = background
        .expect("background database config")
        .database()
        .expect("background database")
        .clone();

    assert_eq!(foreground.pool.max_connections, 16);
    assert_eq!(background.pool.max_connections, 4);
    assert_eq!(
        foreground.pool.max_connections + background.pool.max_connections,
        20
    );
    assert_eq!(foreground.pool.min_connections, 4);
    assert_eq!(background.pool.min_connections, 1);
}

#[test]
fn runtime_pool_split_gives_default_small_server_more_foreground_capacity() {
    let config = GatewayDataConfig::from_database_config(
        SqlDatabaseConfig::new(
            DatabaseDriver::Postgres,
            "postgres://localhost/aether",
            SqlPoolConfig {
                min_connections: 4,
                max_connections: 32,
                ..SqlPoolConfig::default()
            },
        )
        .expect("database config should be valid"),
    );

    let (foreground, background) = config.split_runtime_pools_with_background_max(None);
    let foreground = foreground.database().expect("foreground database");
    let background = background
        .expect("background database config")
        .database()
        .expect("background database")
        .clone();

    assert_eq!(foreground.pool.max_connections, 26);
    assert_eq!(background.pool.max_connections, 6);
    assert_eq!(foreground.pool.min_connections, 4);
    assert_eq!(background.pool.min_connections, 1);
}

#[test]
fn runtime_pool_split_can_be_disabled_or_degrade_for_single_connection() {
    let mut database = SqlDatabaseConfig::from_postgres_config(PostgresPoolConfig {
        database_url: "postgres://localhost/aether".to_string(),
        ..Default::default()
    });
    database.pool.max_connections = 1;
    let config = GatewayDataConfig::from_database_config(database);
    assert!(config
        .split_runtime_pools_with_background_max(Some(1))
        .1
        .is_none());

    let mut database = SqlDatabaseConfig::from_postgres_config(PostgresPoolConfig {
        database_url: "postgres://localhost/aether".to_string(),
        ..Default::default()
    });
    database.pool.max_connections = 8;
    let config = GatewayDataConfig::from_database_config(database);
    assert!(config
        .split_runtime_pools_with_background_max(Some(0))
        .1
        .is_none());
}
