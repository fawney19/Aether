use aether_data_runtime::{DatabaseDriver, SqlDatabaseConfig, SqlPoolConfig};

use super::cli::NodeRoleArg;

const DEFAULT_SQL_POOL_ACQUIRE_TIMEOUT_MS: u64 = 10_000;
const DEFAULT_SQL_POOL_IDLE_TIMEOUT_MS: u64 = 30_000;
const DEFAULT_SQL_POOL_MAX_LIFETIME_MS: u64 = 30 * 60_000;
const DEFAULT_SQL_POOL_STATEMENT_CACHE_CAPACITY: usize = 100;
// Per-process default for server SQL backends. Keep this below common
// database server max_connections defaults; operators can override with
// AETHER_GATEWAY_DATA_POSTGRES_{MIN,MAX}_CONNECTIONS after sizing the DB.
const AUTO_SERVER_SQL_POOL_CONNECTIONS_PER_CPU: u32 = 4;
const AUTO_SERVER_SQL_POOL_MIN_CONNECTIONS_FLOOR: u32 = 4;
const AUTO_SERVER_SQL_POOL_MIN_CONNECTIONS_CAP: u32 = 16;
const AUTO_SERVER_SQL_POOL_MAX_CONNECTIONS_FLOOR: u32 = 32;
const AUTO_SERVER_SQL_POOL_MAX_CONNECTIONS_CAP: u32 = 100;
const DEFAULT_USAGE_QUEUE_WORKERS_CAP: usize = 8;
const AUTO_USAGE_QUEUE_WORKERS_MIN: usize = 2;
const AUTO_USAGE_QUEUE_WORKERS_REQUESTS_PER_WORKER: usize = 128;
const AUTO_USAGE_QUEUE_WORKERS_DB_SHARE_ALL: usize = 4;
const AUTO_USAGE_QUEUE_WORKERS_DB_SHARE_BACKGROUND: usize = 2;
const AUTO_USAGE_WORKER_RECORD_DB_SHARE_ALL: usize = 8;
const AUTO_USAGE_WORKER_RECORD_DB_SHARE_BACKGROUND: usize = 4;
pub(super) const MAX_USAGE_QUEUE_WORKERS: usize = 64;

const AUTO_GATEWAY_REQUESTS_PER_CPU: usize = 1_024;
const MIN_AUTO_GATEWAY_REQUEST_CONCURRENCY: usize = 512;
const MAX_AUTO_GATEWAY_REQUEST_CONCURRENCY: usize = 65_536;
const AUTO_GATEWAY_REQUEST_FD_DIVISOR: usize = 2;
const AUTO_GATEWAY_REQUEST_FD_RESERVE: usize = 256;

fn available_parallelism_u32() -> u32 {
    u32::try_from(available_parallelism_usize())
        .unwrap_or(u32::MAX)
        .max(1)
}

fn available_parallelism_usize() -> usize {
    std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(AUTO_SERVER_SQL_POOL_MIN_CONNECTIONS_FLOOR as usize)
        .max(1)
}

#[cfg(test)]
pub(super) fn automatic_gateway_request_concurrency_for_parallelism(parallelism: usize) -> usize {
    automatic_gateway_request_concurrency_for_capacity(parallelism, None)
}

pub(super) fn automatic_gateway_request_concurrency_for_capacity(
    parallelism: usize,
    fd_soft_limit: Option<usize>,
) -> usize {
    let cpu_limit = parallelism
        .max(1)
        .saturating_mul(AUTO_GATEWAY_REQUESTS_PER_CPU)
        .clamp(
            MIN_AUTO_GATEWAY_REQUEST_CONCURRENCY,
            MAX_AUTO_GATEWAY_REQUEST_CONCURRENCY,
        );
    let fd_limit = fd_soft_limit
        .map(|limit| {
            limit
                .saturating_sub(AUTO_GATEWAY_REQUEST_FD_RESERVE)
                .checked_div(AUTO_GATEWAY_REQUEST_FD_DIVISOR)
                .unwrap_or(1)
                .max(1)
        })
        .unwrap_or(MAX_AUTO_GATEWAY_REQUEST_CONCURRENCY);
    cpu_limit.min(fd_limit).max(1)
}

pub(super) fn automatic_gateway_request_concurrency() -> usize {
    automatic_gateway_request_concurrency_for_capacity(
        available_parallelism_usize(),
        soft_fd_limit(),
    )
}

pub(super) fn soft_fd_limit() -> Option<usize> {
    #[cfg(unix)]
    {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        let result = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) };
        if result == 0 {
            return usize::try_from(limit.rlim_cur).ok();
        }
    }
    None
}

pub(super) fn usage_queue_request_concurrency_hint(
    max_in_flight_requests: Option<usize>,
    distributed_request_limit: Option<usize>,
) -> Option<usize> {
    match (
        max_in_flight_requests.filter(|limit| *limit > 0),
        distributed_request_limit.filter(|limit| *limit > 0),
    ) {
        (Some(local), Some(distributed)) => Some(local.min(distributed)),
        (Some(local), None) => Some(local),
        (None, Some(distributed)) => Some(distributed),
        (None, None) => None,
    }
}

fn usage_queue_workers_for_request_concurrency(request_concurrency: usize) -> usize {
    let workers = request_concurrency
        .saturating_add(AUTO_USAGE_QUEUE_WORKERS_REQUESTS_PER_WORKER - 1)
        / AUTO_USAGE_QUEUE_WORKERS_REQUESTS_PER_WORKER;
    workers.clamp(AUTO_USAGE_QUEUE_WORKERS_MIN, MAX_USAGE_QUEUE_WORKERS)
}

pub(super) fn usage_database_config_for_role<'a>(
    node_role: NodeRoleArg,
    database: Option<&'a SqlDatabaseConfig>,
    isolated_background_database: Option<&'a SqlDatabaseConfig>,
) -> Option<&'a SqlDatabaseConfig> {
    if node_role.isolates_background_database() {
        isolated_background_database.or(database)
    } else {
        database
    }
}

pub(super) fn usage_queue_worker_database_cap(
    node_role: NodeRoleArg,
    database: Option<&SqlDatabaseConfig>,
    database_is_isolated: bool,
) -> usize {
    let Some(database) = database else {
        return MAX_USAGE_QUEUE_WORKERS;
    };

    let max_connections = database.pool.max_connections.max(1) as usize;
    // An isolated pool is already a dedicated background budget. Applying the shared-pool
    // divisor a second time would underutilize that pool.
    if database_is_isolated {
        return max_connections
            .saturating_sub(1)
            .max(1)
            .clamp(1, MAX_USAGE_QUEUE_WORKERS);
    }
    let divisor = if matches!(node_role, NodeRoleArg::Background) {
        AUTO_USAGE_QUEUE_WORKERS_DB_SHARE_BACKGROUND
    } else {
        AUTO_USAGE_QUEUE_WORKERS_DB_SHARE_ALL
    };
    max_connections
        .saturating_add(divisor - 1)
        .checked_div(divisor)
        .unwrap_or(1)
        .clamp(1, MAX_USAGE_QUEUE_WORKERS)
}

pub(super) fn usage_worker_record_concurrency_database_cap(
    node_role: NodeRoleArg,
    database: Option<&SqlDatabaseConfig>,
    database_is_isolated: bool,
) -> Option<usize> {
    let database = database?;

    let max_connections = database.pool.max_connections.max(1) as usize;
    // The isolated background pool has already been carved out of the foreground pool. Keep one
    // connection available for maintenance/health work and use the rest for usage persistence.
    if database_is_isolated {
        return Some(
            max_connections
                .saturating_sub(1)
                .max(1)
                .clamp(1, MAX_USAGE_QUEUE_WORKERS),
        );
    }
    let divisor = if matches!(node_role, NodeRoleArg::Background) {
        AUTO_USAGE_WORKER_RECORD_DB_SHARE_BACKGROUND
    } else {
        AUTO_USAGE_WORKER_RECORD_DB_SHARE_ALL
    };
    Some(
        max_connections
            .checked_div(divisor.max(1))
            .unwrap_or(1)
            .clamp(1, MAX_USAGE_QUEUE_WORKERS),
    )
}

pub(super) fn automatic_usage_queue_workers_for_parallelism(
    parallelism: usize,
    node_role: NodeRoleArg,
    max_in_flight_requests: Option<usize>,
    distributed_request_limit: Option<usize>,
    database: Option<&SqlDatabaseConfig>,
    database_is_isolated: bool,
) -> usize {
    let cpu_default = parallelism.max(1).clamp(
        AUTO_USAGE_QUEUE_WORKERS_MIN,
        DEFAULT_USAGE_QUEUE_WORKERS_CAP,
    );
    let requested =
        usage_queue_request_concurrency_hint(max_in_flight_requests, distributed_request_limit)
            .map(usage_queue_workers_for_request_concurrency)
            .unwrap_or(cpu_default);
    requested
        .min(usage_queue_worker_database_cap(
            node_role,
            database,
            database_is_isolated,
        ))
        .clamp(1, MAX_USAGE_QUEUE_WORKERS)
}

pub(super) fn automatic_usage_queue_workers(
    node_role: NodeRoleArg,
    max_in_flight_requests: Option<usize>,
    distributed_request_limit: Option<usize>,
    database: Option<&SqlDatabaseConfig>,
    database_is_isolated: bool,
) -> usize {
    automatic_usage_queue_workers_for_parallelism(
        available_parallelism_usize(),
        node_role,
        max_in_flight_requests,
        distributed_request_limit,
        database,
        database_is_isolated,
    )
}

pub(super) fn automatic_sql_pool_config(driver: DatabaseDriver) -> SqlPoolConfig {
    automatic_sql_pool_config_for_parallelism(driver, available_parallelism_u32())
}

pub(super) fn automatic_sql_pool_config_for_parallelism(
    driver: DatabaseDriver,
    parallelism: u32,
) -> SqlPoolConfig {
    let (min_connections, max_connections) = match driver {
        DatabaseDriver::Postgres => {
            let cpu_count = parallelism.max(1);
            let max_connections = cpu_count
                .saturating_mul(AUTO_SERVER_SQL_POOL_CONNECTIONS_PER_CPU)
                .clamp(
                    AUTO_SERVER_SQL_POOL_MAX_CONNECTIONS_FLOOR,
                    AUTO_SERVER_SQL_POOL_MAX_CONNECTIONS_CAP,
                );
            let min_connections = cpu_count
                .clamp(
                    AUTO_SERVER_SQL_POOL_MIN_CONNECTIONS_FLOOR,
                    AUTO_SERVER_SQL_POOL_MIN_CONNECTIONS_CAP,
                )
                .min(max_connections);
            (min_connections, max_connections)
        }
    };

    SqlPoolConfig {
        min_connections,
        max_connections,
        acquire_timeout_ms: DEFAULT_SQL_POOL_ACQUIRE_TIMEOUT_MS,
        idle_timeout_ms: DEFAULT_SQL_POOL_IDLE_TIMEOUT_MS,
        max_lifetime_ms: DEFAULT_SQL_POOL_MAX_LIFETIME_MS,
        statement_cache_capacity: DEFAULT_SQL_POOL_STATEMENT_CACHE_CAPACITY,
        require_ssl: false,
    }
}
