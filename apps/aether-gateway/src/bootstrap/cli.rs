use aether_data_runtime::lifecycle::export::ExportDomain;
use aether_data_runtime::{DatabaseDriver, SqlDatabaseConfig};
use aether_gateway::{FrontdoorCorsConfig, FrontdoorUserRpmConfig, VideoTaskTruthSourceMode};
use aether_runtime_base::{
    FileLoggingConfig, LogDestination, LogFormat, LogRotation, ServiceRuntimeConfig,
};
use aether_runtime_state::{RedisClientConfig, RuntimeStateBackendMode, RuntimeStateConfig};
use clap::{Args as ClapArgs, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

use super::data_config::GatewayDataArgs;
use super::http::{
    DEFAULT_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS, DEFAULT_GATEWAY_HTTP_HEADER_MAX_BYTES,
    DEFAULT_GATEWAY_HTTP_HEADER_READ_TIMEOUT_MS, DEFAULT_GATEWAY_HTTP_MAX_HEADERS,
    DEFAULT_GATEWAY_LISTENER_SHARDS, DEFAULT_GATEWAY_LISTEN_BACKLOG,
};
use super::usage_config::GatewayUsageArgs;

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub(super) enum VideoTaskTruthSourceArg {
    PythonSyncReport,
    RustAuthoritative,
}

impl From<VideoTaskTruthSourceArg> for VideoTaskTruthSourceMode {
    fn from(value: VideoTaskTruthSourceArg) -> Self {
        match value {
            VideoTaskTruthSourceArg::PythonSyncReport => VideoTaskTruthSourceMode::PythonSyncReport,
            VideoTaskTruthSourceArg::RustAuthoritative => {
                VideoTaskTruthSourceMode::RustAuthoritative
            }
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub(super) enum DeploymentTopologyArg {
    SingleNode,
    MultiNode,
}

impl DeploymentTopologyArg {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::SingleNode => "single-node",
            Self::MultiNode => "multi-node",
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub(super) enum DatabaseDriverArg {
    Postgres,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub(super) enum DatabaseModeArg {
    Auto,
    VerifyOnly,
}

pub(super) fn resolve_database_mode(
    configured: Option<DatabaseModeArg>,
    legacy_auto_prepare: Option<bool>,
) -> DatabaseModeArg {
    if let Some(configured) = configured {
        return configured;
    }
    if let Some(legacy_auto_prepare) = legacy_auto_prepare {
        return if legacy_auto_prepare {
            DatabaseModeArg::Auto
        } else {
            DatabaseModeArg::VerifyOnly
        };
    }
    DatabaseModeArg::Auto
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub(super) enum ExportDomainArg {
    Users,
    ApiKeys,
    Providers,
    ProviderKeys,
    Endpoints,
    Models,
    GlobalModels,
    AuthModules,
    OAuthProviders,
    UserOAuthLinks,
    UserGroups,
    UserGroupMembers,
    ProxyNodes,
    SystemConfigs,
    Wallets,
    Usage,
    Billing,
    Auxiliary,
}

impl From<ExportDomainArg> for ExportDomain {
    fn from(value: ExportDomainArg) -> Self {
        match value {
            ExportDomainArg::Users => ExportDomain::Users,
            ExportDomainArg::ApiKeys => ExportDomain::ApiKeys,
            ExportDomainArg::Providers => ExportDomain::Providers,
            ExportDomainArg::ProviderKeys => ExportDomain::ProviderKeys,
            ExportDomainArg::Endpoints => ExportDomain::Endpoints,
            ExportDomainArg::Models => ExportDomain::Models,
            ExportDomainArg::GlobalModels => ExportDomain::GlobalModels,
            ExportDomainArg::AuthModules => ExportDomain::AuthModules,
            ExportDomainArg::OAuthProviders => ExportDomain::OAuthProviders,
            ExportDomainArg::UserOAuthLinks => ExportDomain::UserOAuthLinks,
            ExportDomainArg::UserGroups => ExportDomain::UserGroups,
            ExportDomainArg::UserGroupMembers => ExportDomain::UserGroupMembers,
            ExportDomainArg::ProxyNodes => ExportDomain::ProxyNodes,
            ExportDomainArg::SystemConfigs => ExportDomain::SystemConfigs,
            ExportDomainArg::Wallets => ExportDomain::Wallets,
            ExportDomainArg::Usage => ExportDomain::Usage,
            ExportDomainArg::Billing => ExportDomain::Billing,
            ExportDomainArg::Auxiliary => ExportDomain::Auxiliary,
        }
    }
}

impl From<DatabaseDriverArg> for DatabaseDriver {
    fn from(value: DatabaseDriverArg) -> Self {
        match value {
            DatabaseDriverArg::Postgres => DatabaseDriver::Postgres,
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub(super) enum NodeRoleArg {
    All,
    Frontdoor,
    Background,
}

impl NodeRoleArg {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Frontdoor => "frontdoor",
            Self::Background => "background",
        }
    }

    pub(super) const fn spawns_background_tasks(self) -> bool {
        matches!(self, Self::All | Self::Background)
    }

    pub(super) const fn isolates_background_database(self) -> bool {
        matches!(self, Self::All)
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub(super) enum RuntimeBackendArg {
    Auto,
    Redis,
    Memory,
}

impl RuntimeBackendArg {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Redis => "redis",
            Self::Memory => "memory",
        }
    }

    const fn to_runtime_state_backend(self) -> RuntimeStateBackendMode {
        match self {
            Self::Auto => RuntimeStateBackendMode::Auto,
            Self::Redis => RuntimeStateBackendMode::Redis,
            Self::Memory => RuntimeStateBackendMode::Memory,
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub(super) enum GatewayLogFormatArg {
    Pretty,
    Json,
}

impl From<GatewayLogFormatArg> for LogFormat {
    fn from(value: GatewayLogFormatArg) -> Self {
        match value {
            GatewayLogFormatArg::Pretty => LogFormat::Pretty,
            GatewayLogFormatArg::Json => LogFormat::Json,
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub(super) enum GatewayLogDestinationArg {
    Stdout,
    File,
    Both,
}

impl GatewayLogDestinationArg {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Stdout => "stdout",
            Self::File => "file",
            Self::Both => "both",
        }
    }
}

impl From<GatewayLogDestinationArg> for LogDestination {
    fn from(value: GatewayLogDestinationArg) -> Self {
        match value {
            GatewayLogDestinationArg::Stdout => LogDestination::Stdout,
            GatewayLogDestinationArg::File => LogDestination::File,
            GatewayLogDestinationArg::Both => LogDestination::Both,
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub(super) enum GatewayLogRotationArg {
    Hourly,
    Daily,
}

impl GatewayLogRotationArg {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Hourly => "hourly",
            Self::Daily => "daily",
        }
    }
}

impl From<GatewayLogRotationArg> for LogRotation {
    fn from(value: GatewayLogRotationArg) -> Self {
        match value {
            GatewayLogRotationArg::Hourly => LogRotation::Hourly,
            GatewayLogRotationArg::Daily => LogRotation::Daily,
        }
    }
}

pub(super) fn env_var_trimmed(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

#[derive(ClapArgs, Debug, Clone)]
pub(super) struct GatewayFrontdoorArgs {
    #[arg(long, env = "ENVIRONMENT", default_value = "development")]
    pub(super) environment: String,

    #[arg(long, env = "CORS_ORIGINS")]
    pub(super) cors_origins: Option<String>,

    #[arg(long, env = "CORS_ALLOW_CREDENTIALS", default_value_t = true)]
    pub(super) cors_allow_credentials: bool,
}

impl GatewayFrontdoorArgs {
    pub(super) fn cors_config(&self) -> Option<FrontdoorCorsConfig> {
        FrontdoorCorsConfig::from_environment(
            self.environment.trim(),
            self.cors_origins.as_deref(),
            self.cors_allow_credentials,
        )
    }
}

#[derive(ClapArgs, Debug, Clone)]
pub(super) struct GatewayRateLimitArgs {
    #[arg(long, env = "RPM_BUCKET_SECONDS", default_value_t = 60)]
    pub(super) bucket_seconds: u64,

    #[arg(long, env = "RPM_KEY_TTL_SECONDS", default_value_t = 120)]
    pub(super) key_ttl_seconds: u64,

    /// Explicitly allow requests when the shared RPM backend is unavailable.
    /// Keep the secure fail-closed behavior as the production default.
    #[arg(long, env = "RATE_LIMIT_FAIL_OPEN", default_value_t = false)]
    pub(super) fail_open: bool,
}

impl GatewayRateLimitArgs {
    pub(super) fn config(&self) -> FrontdoorUserRpmConfig {
        FrontdoorUserRpmConfig::new(self.bucket_seconds, self.key_ttl_seconds, self.fail_open)
    }
}

#[derive(ClapArgs, Debug, Clone)]
pub(super) struct GatewayLoggingArgs {
    #[arg(long, env = "AETHER_LOG_FORMAT", value_enum, default_value = "pretty")]
    pub(super) log_format: GatewayLogFormatArg,

    #[arg(
        long,
        env = "AETHER_LOG_DESTINATION",
        value_enum,
        default_value = "stdout"
    )]
    pub(super) log_destination: GatewayLogDestinationArg,

    #[arg(long, env = "AETHER_LOG_DIR")]
    pub(super) log_dir: Option<String>,

    #[arg(long, env = "AETHER_LOG_ROTATION", value_enum, default_value = "daily")]
    pub(super) log_rotation: GatewayLogRotationArg,

    #[arg(long, env = "AETHER_LOG_RETENTION_DAYS", default_value_t = 7)]
    pub(super) log_retention_days: u64,

    #[arg(long, env = "AETHER_LOG_MAX_FILES", default_value_t = 30)]
    pub(super) log_max_files: usize,
}

#[derive(Subcommand, Debug, Clone)]
pub(super) enum DataCommand {
    /// Export persistent SQL data to database-neutral JSONL.
    Export(DataExportArgs),
    /// Import database-neutral JSONL into the selected SQL database.
    Import(DataImportArgs),
    /// Copy persistent SQL data directly between two databases without a JSONL file.
    Copy(DataCopyArgs),
    /// Inspect or prepare the configured database.
    Db(DatabaseCommandArgs),
}

#[derive(ClapArgs, Debug, Clone)]
pub(super) struct DatabaseCommandArgs {
    #[command(subcommand)]
    pub(super) command: DatabaseCommand,
}

#[derive(Subcommand, Debug, Clone)]
pub(super) enum DatabaseCommand {
    /// Show whether schema migrations and data backfills are current.
    Status,
    /// Apply pending schema migrations and data backfills.
    Prepare,
}

#[derive(ClapArgs, Debug, Clone)]
pub(super) struct DataExportArgs {
    #[arg(long)]
    pub(super) output: PathBuf,

    /// Atomically replace an existing regular output owned by the current user.
    #[arg(long)]
    pub(super) overwrite: bool,

    #[arg(long, value_enum, value_delimiter = ',')]
    pub(super) domains: Vec<ExportDomainArg>,
}

#[derive(ClapArgs, Debug, Clone)]
pub(super) struct DataImportArgs {
    #[arg(long)]
    pub(super) input: PathBuf,
    #[arg(
        long,
        help = "Preserve passwords and API/management credentials from a trusted import; imported sessions remain revoked. Without this flag identity credentials are revoked."
    )]
    pub(super) preserve_credentials: bool,
}

#[derive(ClapArgs, Debug, Clone)]
pub(super) struct DataCopyArgs {
    #[arg(long, value_enum)]
    pub(super) source_driver: DatabaseDriverArg,

    #[arg(long)]
    pub(super) source_url: String,

    /// Permit a cleartext source connection for a non-loopback database.
    /// Leave unset to require TLS for remote Postgres URLs.
    #[arg(long)]
    pub(super) source_allow_insecure: bool,

    #[arg(long, value_enum)]
    pub(super) target_driver: DatabaseDriverArg,

    #[arg(long)]
    pub(super) target_url: String,

    /// Permit a cleartext target connection for a non-loopback database.
    /// Leave unset to require TLS for remote Postgres URLs.
    #[arg(long)]
    pub(super) target_allow_insecure: bool,

    #[arg(long, value_enum, value_delimiter = ',')]
    pub(super) domains: Vec<ExportDomainArg>,

    #[arg(long)]
    pub(super) omit_request_body_details: bool,
    #[arg(
        long,
        help = "Preserve passwords and API/management credentials from the trusted source; imported sessions remain revoked. The target must use the source encryption key."
    )]
    pub(super) preserve_credentials: bool,
}

impl GatewayLoggingArgs {
    fn apply_to_runtime_config(
        &self,
        mut config: ServiceRuntimeConfig,
    ) -> Result<ServiceRuntimeConfig, std::io::Error> {
        config = config
            .with_log_format(self.log_format.into())
            .with_log_destination(self.log_destination.into());
        if matches!(
            self.log_destination,
            GatewayLogDestinationArg::File | GatewayLogDestinationArg::Both
        ) {
            let log_dir = self
                .log_dir
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "AETHER_LOG_DIR is required when AETHER_LOG_DESTINATION=file|both",
                    )
                })?;
            config = config.with_file_logging(FileLoggingConfig::new(
                log_dir,
                self.log_rotation.into(),
                self.log_retention_days,
                self.log_max_files,
            ));
        }
        Ok(config)
    }
}

#[derive(Parser, Debug)]
#[command(name = "aether-gateway", about)]
pub(super) struct Args {
    #[command(subcommand)]
    pub(super) command: Option<DataCommand>,

    #[arg(long, env = "APP_PORT", default_value_t = 8084)]
    pub(super) app_port: u16,

    /// Bind only to local IPv4 loopback for a workstation deployment.
    #[arg(long, env = "AETHER_GATEWAY_LOOPBACK_ONLY", default_value_t = false)]
    pub(super) loopback_only: bool,

    #[arg(
        long,
        env = "AETHER_GATEWAY_LISTEN_BACKLOG",
        default_value_t = DEFAULT_GATEWAY_LISTEN_BACKLOG
    )]
    pub(super) listen_backlog: i32,

    #[arg(
        long,
        env = "AETHER_GATEWAY_LISTENER_SHARDS",
        default_value_t = DEFAULT_GATEWAY_LISTENER_SHARDS
    )]
    /// Number of SO_REUSEPORT listener shards. 0 selects a high-concurrency default.
    pub(super) listener_shards: usize,

    #[arg(
        long,
        env = "AETHER_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS",
        default_value_t = DEFAULT_GATEWAY_HTTP2_MAX_CONCURRENT_STREAMS
    )]
    pub(super) http2_max_concurrent_streams: u32,

    #[arg(
        long,
        env = "AETHER_GATEWAY_HTTP_HEADER_READ_TIMEOUT_MS",
        default_value_t = DEFAULT_GATEWAY_HTTP_HEADER_READ_TIMEOUT_MS
    )]
    /// Maximum time allowed to receive one complete HTTP request header block.
    pub(super) http_header_read_timeout_ms: u64,

    #[arg(
        long,
        env = "AETHER_GATEWAY_HTTP_HEADER_MAX_BYTES",
        default_value_t = DEFAULT_GATEWAY_HTTP_HEADER_MAX_BYTES
    )]
    /// Maximum HTTP request header bytes (HTTP/2 uses decompressed list size).
    pub(super) http_header_max_bytes: usize,

    #[arg(
        long,
        env = "AETHER_GATEWAY_HTTP_MAX_HEADERS",
        default_value_t = DEFAULT_GATEWAY_HTTP_MAX_HEADERS
    )]
    /// Maximum number of HTTP/1 request header fields.
    pub(super) http_max_headers: usize,

    #[arg(
        long,
        env = "AETHER_GATEWAY_HTTP_SHUTDOWN_TIMEOUT_MS",
        default_value_t = 30_000
    )]
    /// Grace period for HTTP requests and upgraded connections before forced close.
    pub(super) http_shutdown_timeout_ms: u64,

    #[arg(
        long,
        env = "AETHER_GATEWAY_USAGE_SHUTDOWN_TIMEOUT_MS",
        default_value_t = 30_000
    )]
    /// Additional time for request finalizers and local usage buffers to persist.
    pub(super) usage_shutdown_timeout_ms: u64,

    /// 容器内健康检查入口：根据当前 bind 端口探测本地 /health。
    #[arg(long, hide = true, default_value_t = false)]
    pub(super) healthcheck: bool,

    #[arg(
        long,
        hide = true,
        env = "AETHER_GATEWAY_HEALTHCHECK_TIMEOUT_MS",
        default_value_t = 3_000
    )]
    pub(super) healthcheck_timeout_ms: u64,

    #[arg(
        long,
        env = "AETHER_GATEWAY_DEPLOYMENT_TOPOLOGY",
        value_enum,
        default_value = "single-node"
    )]
    pub(super) deployment_topology: DeploymentTopologyArg,

    #[arg(
        long,
        env = "AETHER_GATEWAY_NODE_ROLE",
        value_enum,
        default_value = "all"
    )]
    pub(super) node_role: NodeRoleArg,

    #[arg(long, hide = true, default_value_t = false)]
    pub(super) migrate: bool,

    #[arg(long, hide = true, default_value_t = false)]
    pub(super) apply_backfills: bool,

    /// Database startup policy. Defaults to auto when neither this nor the legacy setting is set.
    #[arg(long, env = "AETHER_GATEWAY_DATABASE_MODE", value_enum)]
    pub(super) database_mode: Option<DatabaseModeArg>,

    /// Legacy compatibility switch. Prefer --database-mode.
    #[arg(
        long,
        env = "AETHER_GATEWAY_AUTO_PREPARE_DATABASE",
        hide = true,
        num_args = 0..=1,
        default_missing_value = "true"
    )]
    pub(super) auto_prepare_database: Option<bool>,

    /// Path to frontend static files directory (SPA). When set, the gateway
    /// serves the frontend directly without nginx.
    #[arg(long, env = "AETHER_GATEWAY_STATIC_DIR")]
    pub(super) static_dir: Option<String>,

    #[arg(
        long,
        env = "AETHER_GATEWAY_VIDEO_TASK_TRUTH_SOURCE_MODE",
        value_enum,
        default_value = "python-sync-report"
    )]
    pub(super) video_task_truth_source_mode: VideoTaskTruthSourceArg,

    #[arg(
        long,
        env = "AETHER_GATEWAY_VIDEO_TASK_POLLER_INTERVAL_MS",
        default_value_t = 5000
    )]
    pub(super) video_task_poller_interval_ms: u64,

    #[arg(
        long,
        env = "AETHER_GATEWAY_VIDEO_TASK_POLLER_BATCH_SIZE",
        default_value_t = 32
    )]
    pub(super) video_task_poller_batch_size: usize,

    #[arg(long, env = "AETHER_GATEWAY_VIDEO_TASK_STORE_PATH")]
    pub(super) video_task_store_path: Option<String>,

    #[arg(long, env = "AETHER_GATEWAY_MAX_IN_FLIGHT_REQUESTS")]
    pub(super) max_in_flight_requests: Option<usize>,

    /// Maximum accepted HTTP TCP connections across all listener shards, including upgrades.
    /// Unset or 0 follows request plus WebSocket capacity, bounded by the FD allowance.
    #[arg(long, env = "AETHER_GATEWAY_MAX_HTTP_CONNECTIONS")]
    pub(super) max_http_connections: Option<usize>,

    /// Maximum number of long-lived public WebSocket connections. When unset,
    /// this follows `max_in_flight_requests` while remaining an independent
    /// gate. Set `AETHER_GATEWAY_MAX_WEBSOCKET_CONNECTIONS` to override it.
    #[arg(long, env = "AETHER_GATEWAY_MAX_WEBSOCKET_CONNECTIONS")]
    pub(super) max_websocket_connections: Option<usize>,

    #[arg(long, env = "AETHER_GATEWAY_DISTRIBUTED_REQUEST_LIMIT")]
    pub(super) distributed_request_limit: Option<usize>,

    /// Optional distributed limit for long-lived WebSocket connections. When
    /// omitted, the distributed request limit is reused; set it to 0 to keep
    /// WebSocket admission local-only.
    #[arg(long, env = "AETHER_GATEWAY_DISTRIBUTED_WEBSOCKET_CONNECTION_LIMIT")]
    pub(super) distributed_websocket_connection_limit: Option<usize>,

    #[arg(long, env = "AETHER_GATEWAY_DISTRIBUTED_REQUEST_REDIS_URL")]
    pub(super) distributed_request_redis_url: Option<String>,

    #[arg(long, env = "AETHER_GATEWAY_DISTRIBUTED_REQUEST_REDIS_KEY_PREFIX")]
    pub(super) distributed_request_redis_key_prefix: Option<String>,

    #[arg(
        long,
        env = "AETHER_GATEWAY_DISTRIBUTED_REQUEST_LEASE_TTL_MS",
        default_value_t = 30_000
    )]
    pub(super) distributed_request_lease_ttl_ms: u64,

    #[arg(
        long,
        env = "AETHER_GATEWAY_DISTRIBUTED_REQUEST_RENEW_INTERVAL_MS",
        default_value_t = 10_000
    )]
    pub(super) distributed_request_renew_interval_ms: u64,

    #[arg(
        long,
        env = "AETHER_GATEWAY_DISTRIBUTED_REQUEST_COMMAND_TIMEOUT_MS",
        default_value_t = 1_000
    )]
    pub(super) distributed_request_command_timeout_ms: u64,

    #[arg(long, env = "AETHER_RUNTIME_BACKEND", value_enum)]
    pub(super) runtime_backend: Option<RuntimeBackendArg>,

    #[arg(long, env = "AETHER_RUNTIME_REDIS_URL")]
    pub(super) runtime_redis_url: Option<String>,

    #[arg(long, env = "AETHER_RUNTIME_REDIS_KEY_PREFIX")]
    pub(super) runtime_redis_key_prefix: Option<String>,

    #[arg(
        long,
        env = "AETHER_RUNTIME_COMMAND_TIMEOUT_MS",
        default_value_t = 2_000
    )]
    pub(super) runtime_command_timeout_ms: u64,

    #[command(flatten)]
    pub(super) data: GatewayDataArgs,

    #[command(flatten)]
    pub(super) usage: GatewayUsageArgs,

    #[command(flatten)]
    pub(super) frontdoor: GatewayFrontdoorArgs,

    #[command(flatten)]
    pub(super) rate_limit: GatewayRateLimitArgs,

    #[command(flatten)]
    pub(super) logging: GatewayLoggingArgs,
}

impl Args {
    pub(super) fn effective_database_mode(&self) -> DatabaseModeArg {
        resolve_database_mode(self.database_mode, self.auto_prepare_database)
    }

    pub(super) fn effective_runtime_backend(
        &self,
        _database: Option<&SqlDatabaseConfig>,
        data_redis_url: Option<&str>,
    ) -> RuntimeBackendArg {
        if let Some(runtime_backend) = self.runtime_backend {
            if !matches!(runtime_backend, RuntimeBackendArg::Auto) {
                return runtime_backend;
            }
        }
        if matches!(self.deployment_topology, DeploymentTopologyArg::MultiNode) {
            return RuntimeBackendArg::Redis;
        }
        if data_redis_url.is_some() {
            RuntimeBackendArg::Redis
        } else {
            RuntimeBackendArg::Memory
        }
    }

    pub(super) fn effective_runtime_redis_url(
        &self,
        data_redis_url: Option<&str>,
    ) -> Option<String> {
        self.runtime_redis_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| data_redis_url.map(ToOwned::to_owned))
    }

    fn effective_runtime_redis_key_prefix(&self) -> Option<String> {
        self.runtime_redis_key_prefix
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                self.data
                    .redis_key_prefix
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(ToOwned::to_owned)
            })
    }

    pub(super) fn runtime_state_config(
        &self,
        runtime_backend: RuntimeBackendArg,
        data_redis_url: Option<&str>,
        blocking_stream_lanes: Option<usize>,
    ) -> RuntimeStateConfig {
        let redis = self
            .effective_runtime_redis_url(data_redis_url)
            .map(|url| RedisClientConfig {
                url,
                key_prefix: self.effective_runtime_redis_key_prefix(),
            });
        RuntimeStateConfig {
            backend: runtime_backend.to_runtime_state_backend(),
            redis,
            command_timeout_ms: Some(self.runtime_command_timeout_ms.max(1)),
            blocking_stream_lanes,
            ..RuntimeStateConfig::default()
        }
    }

    pub(super) fn runtime_config(&self) -> Result<ServiceRuntimeConfig, std::io::Error> {
        let default_log_filter = "aether_gateway=info,aether_data_runtime=info";
        let config = self
            .logging
            .apply_to_runtime_config(ServiceRuntimeConfig::new(
                "aether-gateway",
                default_log_filter,
            ))?;
        Ok(config
            .with_metrics_namespace("aether_gateway")
            .with_node_role(self.node_role.as_str())
            .with_instance_id(resolve_gateway_log_instance_id()))
    }
}

fn resolve_gateway_log_instance_id() -> String {
    env_var_trimmed("AETHER_GATEWAY_INSTANCE_ID")
        .or_else(|| env_var_trimmed("HOSTNAME"))
        .unwrap_or_else(|| "local".to_string())
}
