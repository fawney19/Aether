use aether_crypto::warm_python_fernet_secret;
use aether_data_runtime::{DatabaseDriver, SqlDatabaseConfig, SqlPoolConfig};
use aether_gateway::GatewayDataConfig;
use clap::Args as ClapArgs;

use super::capacity::automatic_sql_pool_config;
use super::cli::DatabaseDriverArg;

const MIN_GATEWAY_DATA_ENCRYPTION_KEY_BYTES: usize = 32;
const INSECURE_GATEWAY_DATA_ENCRYPTION_KEYS: &[&str] = &[
    "change-this-to-another-secure-random-string",
    "change-this-to-a-secure-random-string",
    "dev-encryption-key-do-not-use-in-production",
];

pub(super) fn validate_gateway_data_encryption_key(
    value: Option<&str>,
) -> Result<(), &'static str> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(());
    };
    if value.len() < MIN_GATEWAY_DATA_ENCRYPTION_KEY_BYTES {
        return Err("gateway data encryption key must contain at least 32 bytes");
    }
    if INSECURE_GATEWAY_DATA_ENCRYPTION_KEYS.contains(&value) {
        return Err(
            "gateway data encryption key must not use a published example or development value",
        );
    }
    Ok(())
}

#[derive(ClapArgs, Debug, Clone)]
pub(super) struct GatewayDataArgs {
    #[arg(long, env = "AETHER_DATABASE_DRIVER", global = true)]
    pub(super) database_driver: Option<DatabaseDriverArg>,

    #[arg(long, env = "AETHER_DATABASE_URL", global = true)]
    pub(super) database_url: Option<String>,

    #[arg(long, env = "AETHER_GATEWAY_DATA_POSTGRES_URL", global = true)]
    pub(super) postgres_url: Option<String>,

    #[arg(long, env = "AETHER_GATEWAY_DATA_ENCRYPTION_KEY", global = true)]
    pub(super) encryption_key: Option<String>,

    #[arg(long, env = "AETHER_GATEWAY_DATA_REDIS_URL", global = true)]
    pub(super) redis_url: Option<String>,

    #[arg(long, env = "AETHER_GATEWAY_DATA_REDIS_KEY_PREFIX", global = true)]
    pub(super) redis_key_prefix: Option<String>,

    #[arg(
        long,
        env = "AETHER_GATEWAY_DATA_POSTGRES_MIN_CONNECTIONS",
        global = true
    )]
    pub(super) postgres_min_connections: Option<u32>,

    #[arg(
        long,
        env = "AETHER_GATEWAY_DATA_POSTGRES_MAX_CONNECTIONS",
        global = true
    )]
    pub(super) postgres_max_connections: Option<u32>,

    #[arg(
        long,
        env = "AETHER_GATEWAY_DATA_POSTGRES_ACQUIRE_TIMEOUT_MS",
        global = true
    )]
    pub(super) postgres_acquire_timeout_ms: Option<u64>,

    #[arg(
        long,
        env = "AETHER_GATEWAY_DATA_POSTGRES_IDLE_TIMEOUT_MS",
        global = true
    )]
    pub(super) postgres_idle_timeout_ms: Option<u64>,

    #[arg(
        long,
        env = "AETHER_GATEWAY_DATA_POSTGRES_MAX_LIFETIME_MS",
        global = true
    )]
    pub(super) postgres_max_lifetime_ms: Option<u64>,

    #[arg(
        long,
        env = "AETHER_GATEWAY_DATA_POSTGRES_STATEMENT_CACHE_CAPACITY",
        global = true
    )]
    pub(super) postgres_statement_cache_capacity: Option<usize>,

    #[arg(
        long,
        env = "AETHER_GATEWAY_DATA_POSTGRES_REQUIRE_SSL",
        default_value_t = false,
        global = true
    )]
    pub(super) postgres_require_ssl: bool,
}

impl GatewayDataArgs {
    pub(super) fn validate_encryption_key(&self) -> Result<(), std::io::Error> {
        validate_gateway_data_encryption_key(self.effective_encryption_key().as_deref())
            .map_err(|message| std::io::Error::new(std::io::ErrorKind::InvalidInput, message))
    }

    fn effective_database_driver(&self) -> Option<DatabaseDriver> {
        self.database_driver.map(Into::into).or_else(|| {
            self.database_url
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .and_then(DatabaseDriver::from_database_url)
        })
    }

    fn effective_database_url(&self) -> Option<String> {
        let configured_url = self
            .database_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
        let legacy_postgres_url = self
            .postgres_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
        let generic_database_url = std::env::var("DATABASE_URL")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());

        resolve_database_url(
            self.effective_database_driver(),
            configured_url,
            legacy_postgres_url,
            generic_database_url,
        )
    }

    pub(super) fn effective_sql_database_config(&self) -> Option<SqlDatabaseConfig> {
        let url = self.effective_database_url()?;
        let driver = self
            .effective_database_driver()
            .or_else(|| DatabaseDriver::from_database_url(&url))
            .unwrap_or(DatabaseDriver::Postgres);

        Some(SqlDatabaseConfig {
            driver,
            url,
            pool: self.effective_sql_pool_config(driver),
        })
    }

    fn effective_sql_pool_config(&self, driver: DatabaseDriver) -> SqlPoolConfig {
        let auto = automatic_sql_pool_config(driver);
        let mut min_connections = self
            .postgres_min_connections
            .unwrap_or(auto.min_connections);
        let mut max_connections = self
            .postgres_max_connections
            .unwrap_or(auto.max_connections)
            .max(1);

        match (self.postgres_min_connections, self.postgres_max_connections) {
            (None, Some(_)) if min_connections > max_connections => {
                min_connections = max_connections;
            }
            (Some(_), None) if max_connections < min_connections => {
                max_connections = min_connections.max(1);
            }
            _ => {}
        }

        SqlPoolConfig {
            min_connections,
            max_connections,
            acquire_timeout_ms: self
                .postgres_acquire_timeout_ms
                .unwrap_or(auto.acquire_timeout_ms),
            idle_timeout_ms: self
                .postgres_idle_timeout_ms
                .unwrap_or(auto.idle_timeout_ms),
            max_lifetime_ms: self
                .postgres_max_lifetime_ms
                .unwrap_or(auto.max_lifetime_ms),
            statement_cache_capacity: self
                .postgres_statement_cache_capacity
                .unwrap_or(auto.statement_cache_capacity),
            require_ssl: self.postgres_require_ssl,
        }
    }

    pub(super) fn effective_redis_url(&self) -> Option<String> {
        self.redis_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                std::env::var("REDIS_URL")
                    .ok()
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
            })
    }

    fn effective_encryption_key(&self) -> Option<String> {
        self.encryption_key
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                std::env::var("ENCRYPTION_KEY")
                    .ok()
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
            })
    }

    pub(super) fn configured_encryption_key_mismatch(&self) -> bool {
        let gateway_value = std::env::var("AETHER_GATEWAY_DATA_ENCRYPTION_KEY")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let default_value = std::env::var("ENCRYPTION_KEY")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());

        matches!(
            (gateway_value, default_value),
            (Some(gateway_value), Some(default_value)) if gateway_value != default_value
        )
    }

    pub(super) fn to_config(&self) -> GatewayDataConfig {
        let database = self.effective_sql_database_config();

        let config = match database {
            Some(database) => GatewayDataConfig::from_database_config(database),
            None => GatewayDataConfig::disabled(),
        };

        match self.effective_encryption_key() {
            Some(value) => {
                warm_python_fernet_secret(&value);
                config.with_encryption_key(value)
            }
            None => config,
        }
    }
}

pub(super) fn resolve_database_url(
    driver: Option<DatabaseDriver>,
    configured_url: Option<String>,
    legacy_postgres_url: Option<String>,
    generic_database_url: Option<String>,
) -> Option<String> {
    if configured_url.is_some() {
        return configured_url;
    }

    match driver {
        Some(DatabaseDriver::Postgres) | None => legacy_postgres_url.or(generic_database_url),
    }
}
