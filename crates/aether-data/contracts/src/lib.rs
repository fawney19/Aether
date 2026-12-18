//! Repository facade. Domain crates can use the narrower contracts directly.
pub mod repository;

pub use aether_data_types::{
    database, migration, DataLayerError, DatabaseDriver, PendingMigrationInfo, PostgresPoolConfig,
    SqlDatabaseConfig, SqlPoolConfig,
};
