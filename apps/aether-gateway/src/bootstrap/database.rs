use aether_data_runtime::{DatabaseDriver, SqlDatabaseConfig};
use aether_gateway::AppState;
use tracing::{info, warn};

use super::cli::{Args, DatabaseCommand, DatabaseCommandArgs, DatabaseModeArg};
use super::data_config::GatewayDataArgs;

pub(super) async fn run_database_command(
    args: &DatabaseCommandArgs,
    data: &GatewayDataArgs,
) -> Result<(), Box<dyn std::error::Error>> {
    match args.command {
        DatabaseCommand::Status => run_database_status(data).await,
        DatabaseCommand::Prepare => run_database_prepare(data).await,
    }
}

fn database_maintenance_state(
    data: &GatewayDataArgs,
) -> Result<(DatabaseDriver, AppState), Box<dyn std::error::Error>> {
    let database = required_sql_database_config(data)?;
    let driver = database.driver;
    let state = AppState::new()?.with_data_config(data.to_config())?;
    Ok((driver, state))
}

async fn run_database_status(data: &GatewayDataArgs) -> Result<(), Box<dyn std::error::Error>> {
    let (driver, state) = database_maintenance_state(data)?;
    let pending_migrations = state
        .pending_database_migrations()
        .await?
        .unwrap_or_default();

    if let Some(next) = pending_migrations.first() {
        println!("database {driver}: preparation required");
        println!("pending migrations: {}", pending_migrations.len());
        println!("next migration: {} ({})", next.version, next.description);
        println!("pending backfills: not checked until migrations are current");
        println!("run `aether-gateway db prepare`");
        return Ok(());
    }

    let pending_backfills = state
        .pending_database_backfills()
        .await?
        .unwrap_or_default();
    if let Some(next) = pending_backfills.first() {
        println!("database {driver}: preparation required");
        println!("pending migrations: 0");
        println!("pending backfills: {}", pending_backfills.len());
        println!("next backfill: {} ({})", next.version, next.description);
        println!("run `aether-gateway db prepare`");
        return Ok(());
    }

    println!("database {driver}: ready (schema and backfills are current)");
    Ok(())
}

pub(super) async fn run_database_prepare(
    data: &GatewayDataArgs,
) -> Result<(), Box<dyn std::error::Error>> {
    let (driver, state) = database_maintenance_state(data)?;
    prepare_database_startup_requirements(&state, DatabaseModeArg::Auto).await?;
    println!("database {driver}: ready (schema and backfills are current)");
    Ok(())
}

pub(super) fn required_sql_database_config(
    data: &GatewayDataArgs,
) -> Result<SqlDatabaseConfig, Box<dyn std::error::Error>> {
    data.effective_sql_database_config().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "AETHER_DATABASE_DRIVER/AETHER_DATABASE_URL, AETHER_GATEWAY_DATA_POSTGRES_URL, or DATABASE_URL is required",
        )
        .into()
    })
}

pub(super) async fn run_explicit_migrations(args: &Args) -> Result<(), Box<dyn std::error::Error>> {
    if args.data.effective_sql_database_config().is_none() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "AETHER_DATABASE_DRIVER/AETHER_DATABASE_URL, AETHER_GATEWAY_DATA_POSTGRES_URL, or DATABASE_URL is required when running --migrate",
        )
        .into());
    }

    if args.data.configured_encryption_key_mismatch() {
        warn!(
            "AETHER_GATEWAY_DATA_ENCRYPTION_KEY differs from ENCRYPTION_KEY; aether-gateway will prefer the gateway-specific value"
        );
    }

    args.data.validate_encryption_key()?;
    let state = AppState::new()?.with_data_config(args.data.to_config())?;
    let pending = state
        .pending_database_migrations()
        .await?
        .unwrap_or_default();
    if pending.is_empty() {
        info!(
            pending_migrations = 0,
            "database migrations already up to date"
        );
        return Ok(());
    }

    let next = pending
        .first()
        .expect("pending migrations should have a first element");
    info!(
        pending_migrations = pending.len(),
        next_version = next.version,
        next_description = %next.description,
        pending_versions = %format_pending_migrations(&pending),
        "running database migrations by explicit request..."
    );
    if state.run_database_migrations().await? {
        info!("database migrations complete");
    }
    Ok(())
}

pub(super) async fn run_explicit_backfills(args: &Args) -> Result<(), Box<dyn std::error::Error>> {
    let database = args.data.effective_sql_database_config().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "AETHER_DATABASE_DRIVER/AETHER_DATABASE_URL, AETHER_GATEWAY_DATA_POSTGRES_URL, or DATABASE_URL is required when running --apply-backfills",
        )
    })?;
    args.data.validate_encryption_key()?;
    let state = AppState::new()?.with_data_config(args.data.to_config())?;
    ensure_database_schema_is_current(&state).await?;

    let pending = state
        .pending_database_backfills()
        .await?
        .unwrap_or_default();
    if pending.is_empty() {
        info!(
            driver = %database.driver,
            pending_backfills = 0,
            "database backfills already up to date"
        );
        return Ok(());
    }

    let next = pending
        .first()
        .expect("pending backfills should have a first element");
    info!(
        pending_backfills = pending.len(),
        next_version = next.version,
        next_description = %next.description,
        pending_versions = %format_pending_backfills(&pending),
        "running database backfills by explicit request..."
    );
    if state.run_database_backfills().await? {
        info!("database backfills complete");
    }
    Ok(())
}

pub(super) async fn prepare_database_startup_requirements(
    state: &AppState,
    database_mode: DatabaseModeArg,
) -> Result<(), Box<dyn std::error::Error>> {
    if matches!(database_mode, DatabaseModeArg::VerifyOnly) {
        ensure_database_schema_is_current(state).await?;
        ensure_database_backfills_are_current(state).await?;
        return Ok(());
    }

    info!("database preparation enabled; applying pending migrations and backfills");

    let Some(pending_migrations) = state.prepare_database_for_startup().await? else {
        return Ok(());
    };
    if !pending_migrations.is_empty() {
        let next = pending_migrations
            .first()
            .expect("pending migrations should have a first element");
        info!(
            pending_migrations = pending_migrations.len(),
            next_version = next.version,
            next_description = %next.description,
            pending_versions = %format_pending_migrations(&pending_migrations),
            "running database migrations during database preparation..."
        );
        if state.run_database_migrations().await? {
            info!("database migrations complete");
        }
    }

    let Some(pending_backfills) = state.pending_database_backfills().await? else {
        return Ok(());
    };
    if pending_backfills.is_empty() {
        return Ok(());
    }

    let next = pending_backfills
        .first()
        .expect("pending backfills should have a first element");
    info!(
        pending_backfills = pending_backfills.len(),
        next_version = next.version,
        next_description = %next.description,
        pending_versions = %format_pending_backfills(&pending_backfills),
        "running database backfills during database preparation..."
    );
    if state.run_database_backfills().await? {
        info!("database backfills complete");
    }

    Ok(())
}

fn format_pending_migrations(
    pending: &[aether_data_runtime::lifecycle::migrate::PendingMigrationInfo],
) -> String {
    pending
        .iter()
        .map(|migration| format!("{} ({})", migration.version, migration.description))
        .collect::<Vec<_>>()
        .join(", ")
}

fn format_pending_backfills(
    pending: &[aether_data_runtime::lifecycle::backfill::PendingBackfillInfo],
) -> String {
    pending
        .iter()
        .map(|backfill| format!("{} ({})", backfill.version, backfill.description))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) async fn ensure_database_backfills_are_current(
    state: &AppState,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(pending) = state.pending_database_backfills().await? else {
        return Ok(());
    };
    if pending.is_empty() {
        return Ok(());
    }

    let next = pending
        .first()
        .expect("pending backfills should have a first element");
    Err(pending_backfills_error(pending.len(), next.version, &next.description).into())
}

pub(super) async fn ensure_database_schema_is_current(
    state: &AppState,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(pending) = state.pending_database_migrations().await? else {
        return Ok(());
    };
    if pending.is_empty() {
        return Ok(());
    }

    let next = pending
        .first()
        .expect("pending migrations should have a first element");
    Err(pending_schema_error(pending.len(), next.version, &next.description).into())
}

pub(super) fn pending_schema_error(
    pending_count: usize,
    next_version: i64,
    next_description: &str,
) -> std::io::Error {
    std::io::Error::other(format!(
        "database schema is behind by {} migration(s); next pending migration is {} ({})\nrun `aether-gateway db prepare` before starting the service",
        pending_count, next_version, next_description
    ))
}

pub(super) fn pending_backfills_error(
    pending_count: usize,
    next_version: i64,
    next_description: &str,
) -> std::io::Error {
    std::io::Error::other(format!(
        "database backfills are behind by {} backfill(s); next pending backfill is {} ({})\nrun `aether-gateway db prepare` before starting the service",
        pending_count, next_version, next_description
    ))
}
