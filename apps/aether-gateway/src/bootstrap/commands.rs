use aether_data_runtime::lifecycle::export::{
    copy_database_records, export_database_jsonl, import_database_jsonl_with_options,
    DataCopyOptions, DataImportOptions, ExportDomain,
};
use aether_data_runtime::{DatabaseDriver, SqlDatabaseConfig, SqlPoolConfig};
use std::io;
use tracing::{info, warn};

use super::cli::{
    DataCommand, DataCopyArgs, DataExportArgs, DataImportArgs, DatabaseDriverArg, ExportDomainArg,
};
use super::data_config::GatewayDataArgs;
use super::database::{required_sql_database_config, run_database_command};
use super::transfer_files::{read_data_import_input, write_atomic_private_export};

pub(super) async fn run_data_command(
    command: &DataCommand,
    data: &GatewayDataArgs,
) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        DataCommand::Export(args) => run_data_export(args, data).await,
        DataCommand::Import(args) => run_data_import(args, data).await,
        DataCommand::Copy(args) => run_data_copy(args).await,
        DataCommand::Db(args) => run_database_command(args, data).await,
    }
}

fn requested_export_domains(args: &DataExportArgs) -> Vec<ExportDomain> {
    requested_domains(&args.domains)
}

fn requested_domains(domains: &[ExportDomainArg]) -> Vec<ExportDomain> {
    domains.iter().copied().map(Into::into).collect::<Vec<_>>()
}

fn current_unix_secs() -> Result<u64, std::time::SystemTimeError> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs())
}

async fn run_data_export(
    args: &DataExportArgs,
    data: &GatewayDataArgs,
) -> Result<(), Box<dyn std::error::Error>> {
    let database = required_sql_database_config(data)?;
    let driver = database.driver;
    let domains = requested_export_domains(args);
    let created_at_unix_secs = current_unix_secs()?;
    let encoded = export_database_jsonl(database, domains, created_at_unix_secs).await?;

    write_atomic_private_export(&args.output, encoded.as_bytes(), args.overwrite)?;
    info!(
        driver = %driver,
        output = %args.output.display(),
        bytes = encoded.len(),
        "database export complete"
    );
    println!(
        "exported {} bytes from {} to {}",
        encoded.len(),
        driver,
        args.output.display()
    );
    Ok(())
}

async fn run_data_import(
    args: &DataImportArgs,
    data: &GatewayDataArgs,
) -> Result<(), Box<dyn std::error::Error>> {
    let database = required_sql_database_config(data)?;
    let driver = database.driver;
    let input_path = args.input.clone();
    let input = tokio::task::spawn_blocking(move || read_data_import_input(&input_path)).await??;
    if !args.preserve_credentials {
        warn!("identity credentials will be revoked; use --preserve-credentials only for trusted recovery or migration");
    }
    let imported = import_database_jsonl_with_options(
        database,
        &input,
        DataImportOptions {
            preserve_credentials: args.preserve_credentials,
        },
    )
    .await?;

    info!(
        driver = %driver,
        input = %args.input.display(),
        imported,
        preserve_credentials = args.preserve_credentials,
        "database import complete"
    );
    println!(
        "imported {} records into {} from {}",
        imported,
        driver,
        args.input.display()
    );
    Ok(())
}

fn copy_database_host_is_literal_loopback(host: &str) -> bool {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let Ok(address) = host.parse::<std::net::IpAddr>() else {
        return false;
    };
    match address {
        std::net::IpAddr::V4(address) => address.is_loopback(),
        std::net::IpAddr::V6(address) => {
            address.is_loopback()
                || address
                    .to_ipv4_mapped()
                    .is_some_and(|mapped| mapped.is_loopback())
        }
    }
}

fn copy_database_url_is_literal_loopback(
    driver: DatabaseDriver,
    url: &str,
    label: &str,
) -> Result<bool, io::Error> {
    // Parse with the same SQLx driver that will open the pool. This preserves
    // query-parameter overrides such as PostgreSQL `host`/`hostaddr` and
    // PostgreSQL Unix `socket` paths, which URL authority inspection
    // alone would miss.
    match driver {
        DatabaseDriver::Postgres => {
            let options = url
                .parse::<sqlx::postgres::PgConnectOptions>()
                .map_err(|error| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("{label} database URL is invalid: {error}"),
                    )
                })?;
            Ok(options.get_socket().is_some()
                || copy_database_host_is_literal_loopback(options.get_host()))
        }
    }
}

pub(super) fn copy_database_config(
    driver: DatabaseDriverArg,
    url: &str,
    label: &str,
    allow_insecure: bool,
) -> Result<SqlDatabaseConfig, Box<dyn std::error::Error>> {
    let url = url.trim();
    if url.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{label} database URL must not be empty"),
        )
        .into());
    }
    let driver = DatabaseDriver::from(driver);
    // A loopback exception preserves the existing local-development workflow,
    // while every named/remote SQL host defaults to an encrypted connection.
    // `allow_insecure` is deliberately endpoint-specific so a local source
    // does not silently downgrade a remote target (or vice versa).
    let literal_loopback = copy_database_url_is_literal_loopback(driver, url, label)?;
    let require_ssl = !allow_insecure && !literal_loopback;
    Ok(SqlDatabaseConfig::new(
        driver,
        url,
        SqlPoolConfig {
            require_ssl,
            ..SqlPoolConfig::default()
        },
    )?)
}

async fn run_data_copy(args: &DataCopyArgs) -> Result<(), Box<dyn std::error::Error>> {
    let source = copy_database_config(
        args.source_driver,
        &args.source_url,
        "source",
        args.source_allow_insecure,
    )?;
    let target = copy_database_config(
        args.target_driver,
        &args.target_url,
        "target",
        args.target_allow_insecure,
    )?;
    let source_driver = source.driver;
    let target_driver = target.driver;
    let domains = requested_domains(&args.domains);
    let created_at_unix_secs = current_unix_secs()?;
    if !args.preserve_credentials {
        warn!("identity credentials will be revoked; use --preserve-credentials only for trusted recovery or migration");
    }
    let imported = copy_database_records(
        source,
        target,
        domains,
        created_at_unix_secs,
        DataCopyOptions {
            omit_request_body_details: args.omit_request_body_details,
            preserve_credentials: args.preserve_credentials,
        },
    )
    .await?;

    info!(
        source_driver = %source_driver,
        target_driver = %target_driver,
        imported,
        preserve_credentials = args.preserve_credentials,
        "database copy complete"
    );
    println!(
        "copied {} records from {} to {} without a JSONL file",
        imported, source_driver, target_driver
    );
    Ok(())
}
