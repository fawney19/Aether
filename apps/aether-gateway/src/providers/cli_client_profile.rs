//! CLI 客户端画像的统一发布、官方版本刷新与每节点缓存同步。
//!
//! 每个客户端由一份 [`CliClientProfileSpec`] 描述：官方 npm 发布源、平台包校验规则、
//! 运行时缓存键、环境变量开关与画像发布函数。刷新逻辑本身与客户端无关。

use std::collections::BTreeMap;
use std::future::Future;
use std::time::Duration;

use aether_runtime_state::RuntimeState;
use futures_util::StreamExt as _;
use reqwest::{redirect::Policy, Client};
use semver::Version;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::background::task_runtime::{
    TASK_KEY_CLAUDE_CODE_CLIENT_PROFILE, TASK_KEY_CODEX_CLIENT_PROFILE,
};
use crate::execution::serving::api::{codex_client_version, set_codex_cli_version};
use crate::execution::serving::transport::claude_code::{
    claude_code_client_version, set_claude_code_cli_version,
};
use crate::AppState;

const PROFILE_CACHE_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const PROFILE_REFRESH_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const PROFILE_SYNC_INTERVAL: Duration = Duration::from_secs(60);
const RELEASE_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const RELEASE_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RELEASE_BYTES: usize = 256 * 1024;

/// 单个 CLI 客户端的发布源、校验规则、缓存与运行时画像发布方式。
#[derive(Clone, Copy)]
pub(crate) struct CliClientProfileSpec {
    /// 日志中的客户端标识。
    client: &'static str,
    /// 官方 npm stable 标签的发布元数据地址。
    release_endpoint: &'static str,
    stable_channel: Option<&'static str>,
    refresh_interval: Duration,
    package_name: &'static str,
    /// 同一发布必须同时携带的平台二进制包。
    platform_targets: &'static [&'static str],
    /// 根据包名、平台与版本给出期望的 optionalDependencies 条目。
    platform_dependency: fn(&str, &str, &str) -> (String, String),
    cache_key: &'static str,
    refresh_env: &'static str,
    fixed_version_env: &'static str,
    task_key: &'static str,
    active_version: fn() -> String,
    publish_version: fn(&str) -> Result<(), &'static str>,
}

fn codex_platform_dependency(package: &str, target: &str, version: &str) -> (String, String) {
    (
        format!("{package}-{target}"),
        format!("npm:{package}@{version}-{target}"),
    )
}

fn claude_code_platform_dependency(package: &str, target: &str, version: &str) -> (String, String) {
    (format!("{package}-{target}"), version.to_owned())
}

fn publish_codex_version(version: &str) -> Result<(), &'static str> {
    set_codex_cli_version(version).map(|_| ())
}

fn publish_claude_code_version(version: &str) -> Result<(), &'static str> {
    set_claude_code_cli_version(version).map(|_| ())
}

pub(crate) static CODEX_CLI_PROFILE: CliClientProfileSpec = CliClientProfileSpec {
    client: "codex",
    stable_channel: None,
    refresh_interval: PROFILE_REFRESH_INTERVAL,
    release_endpoint: "https://registry.npmjs.org/@openai%2Fcodex/latest",
    package_name: "@openai/codex",
    platform_targets: &[
        "darwin-arm64",
        "darwin-x64",
        "linux-arm64",
        "linux-x64",
        "win32-arm64",
        "win32-x64",
    ],
    platform_dependency: codex_platform_dependency,
    cache_key: "aether:codex:client-profile:v1",
    refresh_env: "AETHER_CODEX_CLIENT_PROFILE_REFRESH",
    fixed_version_env: "AETHER_CODEX_CLIENT_VERSION",
    task_key: TASK_KEY_CODEX_CLIENT_PROFILE,
    active_version: codex_client_version,
    publish_version: publish_codex_version,
};

/// Claude Code 跟随 npm `latest` 标签，与官方 CLI 默认的自动更新通道一致。
/// 仅 CLI 版本（User-Agent 与 billing cc_version）随发布刷新；Stainless SDK 与运行时
/// 指纹仍由 transport crate 中带版本号的身份模板统一维护。
pub(crate) static CLAUDE_CODE_CLI_PROFILE: CliClientProfileSpec = CliClientProfileSpec {
    client: "claude_code",
    stable_channel: None,
    refresh_interval: PROFILE_REFRESH_INTERVAL,
    release_endpoint: "https://registry.npmjs.org/@anthropic-ai%2Fclaude-code/latest",
    package_name: "@anthropic-ai/claude-code",
    platform_targets: &[
        "darwin-arm64",
        "darwin-x64",
        "linux-arm64",
        "linux-x64",
        "linux-arm64-musl",
        "linux-x64-musl",
        "win32-arm64",
        "win32-x64",
    ],
    platform_dependency: claude_code_platform_dependency,
    cache_key: "aether:claude_code:client-profile:v1",
    refresh_env: "AETHER_CLAUDE_CODE_CLIENT_PROFILE_REFRESH",
    fixed_version_env: "AETHER_CLAUDE_CODE_CLIENT_VERSION",
    task_key: TASK_KEY_CLAUDE_CODE_CLIENT_PROFILE,
    active_version: claude_code_client_version,
    publish_version: publish_claude_code_version,
};

fn publish_xai_version(version: &str) -> Result<(), &'static str> {
    aether_provider_transport::xai::set_xai_client_version(version).map(|_| ())
}
fn publish_gemini_version(version: &str) -> Result<(), &'static str> {
    aether_provider_transport::gemini_cli::set_gemini_cli_client_version(version).map(|_| ())
}

pub(crate) static XAI_CLI_PROFILE: CliClientProfileSpec = CliClientProfileSpec {
    client: "xai",
    release_endpoint: "https://registry.npmjs.org/@xai-official%2Fgrok/latest",
    stable_channel: Some("https://x.ai/cli/stable"),
    refresh_interval: Duration::from_secs(3 * 60 * 60),
    package_name: "@xai-official/grok",
    platform_targets: &[
        "darwin-arm64",
        "darwin-x64",
        "linux-arm64",
        "linux-x64",
        "win32-arm64",
        "win32-x64",
    ],
    platform_dependency: claude_code_platform_dependency,
    cache_key: "aether:xai:client-profile:v1",
    refresh_env: "AETHER_XAI_CLIENT_PROFILE_REFRESH",
    fixed_version_env: "AETHER_XAI_CLIENT_VERSION",
    task_key: crate::background::task_runtime::TASK_KEY_XAI_CLIENT_PROFILE,
    active_version: aether_provider_transport::xai::xai_client_version,
    publish_version: publish_xai_version,
};
pub(crate) static GEMINI_CLI_PROFILE: CliClientProfileSpec = CliClientProfileSpec {
    client: "gemini_cli",
    release_endpoint: "https://registry.npmjs.org/@google%2Fgemini-cli/latest",
    stable_channel: None,
    refresh_interval: PROFILE_REFRESH_INTERVAL,
    package_name: "@google/gemini-cli",
    // Official JS bundle has no same-version platform packages.
    platform_targets: &[],
    platform_dependency: claude_code_platform_dependency,
    cache_key: "aether:gemini_cli:client-profile:v1",
    refresh_env: "AETHER_GEMINI_CLI_CLIENT_PROFILE_REFRESH",
    fixed_version_env: "AETHER_GEMINI_CLI_CLIENT_VERSION",
    task_key: crate::background::task_runtime::TASK_KEY_GEMINI_CLI_CLIENT_PROFILE,
    active_version: aether_provider_transport::gemini_cli::gemini_cli_client_version,
    publish_version: publish_gemini_version,
};
pub(crate) static CLI_PROFILES: &[&CliClientProfileSpec] = &[
    &CODEX_CLI_PROFILE,
    &CLAUDE_CODE_CLI_PROFILE,
    &XAI_CLI_PROFILE,
    &GEMINI_CLI_PROFILE,
];
impl CliClientProfileSpec {
    pub(crate) fn task_key(&self) -> &'static str {
        self.task_key
    }
    pub(crate) fn client_name(&self) -> &'static str {
        self.client
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NpmRelease {
    name: String,
    version: String,
    #[serde(default)]
    optional_dependencies: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize, Serialize)]
struct CachedProfile {
    version: String,
    verified_at_unix_secs: u64,
}

#[derive(Debug, thiserror::Error)]
enum ProfileRefreshError {
    #[error("CLI release client initialization failed: {0}")]
    Client(#[from] reqwest::Error),
    #[error("CLI release request returned HTTP {0}")]
    HttpStatus(u16),
    #[error("CLI release response exceeded {MAX_RELEASE_BYTES} bytes")]
    ResponseTooLarge,
    #[error("CLI release metadata is invalid")]
    InvalidMetadata,
    #[error("CLI release version is older than the active profile")]
    Rollback,
    #[error("CLI profile cache operation failed: {0}")]
    Cache(String),
    #[error("stable channel failed ({stable}); npm fallback failed ({npm})")]
    AllSourcesFailed { stable: String, npm: String },
}

fn version_sequence(version: &str) -> Result<u64, ProfileRefreshError> {
    let parsed = Version::parse(version).map_err(|_| ProfileRefreshError::InvalidMetadata)?;
    if !parsed.pre.is_empty()
        || !parsed.build.is_empty()
        || parsed.major > 999
        || parsed.minor > 999
        || parsed.patch > 999
    {
        return Err(ProfileRefreshError::InvalidMetadata);
    }
    Ok(1 + parsed.major * 1_000_000 + parsed.minor * 1_000 + parsed.patch)
}

/// 校验官方 npm 标签及全部平台依赖来自同一版本发布。
fn parse_cli_release(
    spec: &CliClientProfileSpec,
    bytes: &[u8],
) -> Result<String, ProfileRefreshError> {
    if bytes.len() > MAX_RELEASE_BYTES {
        return Err(ProfileRefreshError::ResponseTooLarge);
    }
    let release = serde_json::from_slice::<NpmRelease>(bytes)
        .map_err(|_| ProfileRefreshError::InvalidMetadata)?;
    let sequence = version_sequence(&release.version)?;
    if sequence == 0
        || release.name != spec.package_name
        || spec.platform_targets.iter().any(|target| {
            let (name, expected) =
                (spec.platform_dependency)(spec.package_name, target, &release.version);
            release.optional_dependencies.get(&name) != Some(&expected)
        })
    {
        return Err(ProfileRefreshError::InvalidMetadata);
    }
    Ok(release.version)
}

fn refresh_enabled_from(value: Option<&str>) -> bool {
    !value.is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off"
        )
    })
}

fn refresh_enabled(spec: &CliClientProfileSpec) -> bool {
    refresh_enabled_from(std::env::var(spec.refresh_env).ok().as_deref())
}

fn fixed_version_from(value: Option<&str>) -> Option<String> {
    let value = value?.trim();
    if value.is_empty() || version_sequence(value).is_err() {
        None
    } else {
        Some(value.to_owned())
    }
}

fn fixed_version_override(spec: &CliClientProfileSpec) -> Option<String> {
    let value = std::env::var(spec.fixed_version_env).ok()?;
    let version = fixed_version_from(Some(&value));
    if version.is_none() {
        warn!(
            event_name = "cli_client_profile_fixed_version_invalid",
            client = spec.client,
            env = spec.fixed_version_env,
            "fixed CLI client version is invalid; using cached or built-in profile"
        );
    }
    version
}

fn build_release_client() -> Result<Client, ProfileRefreshError> {
    Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(Policy::none())
        .connect_timeout(RELEASE_CONNECT_TIMEOUT)
        .timeout(RELEASE_REQUEST_TIMEOUT)
        .build()
        .map_err(ProfileRefreshError::Client)
}

async fn fetch_bounded(client: &Client, url: &str) -> Result<Vec<u8>, ProfileRefreshError> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(ProfileRefreshError::Client)?;
    if !response.status().is_success() {
        return Err(ProfileRefreshError::HttpStatus(response.status().as_u16()));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RELEASE_BYTES as u64)
    {
        return Err(ProfileRefreshError::ResponseTooLarge);
    }

    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(ProfileRefreshError::Client)?;
        if bytes.len().saturating_add(chunk.len()) > MAX_RELEASE_BYTES {
            return Err(ProfileRefreshError::ResponseTooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn parse_stable_channel(bytes: &[u8]) -> Result<String, ProfileRefreshError> {
    if bytes.len() > MAX_RELEASE_BYTES {
        return Err(ProfileRefreshError::ResponseTooLarge);
    }
    let version = std::str::from_utf8(bytes)
        .map_err(|_| ProfileRefreshError::InvalidMetadata)?
        .trim();
    version_sequence(version)?;
    Ok(version.to_owned())
}

async fn fetch_latest_with_fallback<S, SF, N, NF>(
    stable: S,
    npm: N,
) -> Result<String, ProfileRefreshError>
where
    S: FnOnce() -> SF,
    SF: Future<Output = Result<String, ProfileRefreshError>>,
    N: FnOnce() -> NF,
    NF: Future<Output = Result<String, ProfileRefreshError>>,
{
    match stable().await {
        Ok(version) => Ok(version),
        Err(stable) => npm()
            .await
            .map_err(|npm| ProfileRefreshError::AllSourcesFailed {
                stable: stable.to_string(),
                npm: npm.to_string(),
            }),
    }
}

async fn fetch_latest_cli_version(
    spec: &CliClientProfileSpec,
    client: &Client,
) -> Result<String, ProfileRefreshError> {
    let npm =
        || async { parse_cli_release(spec, &fetch_bounded(client, spec.release_endpoint).await?) };
    if let Some(url) = spec.stable_channel {
        fetch_latest_with_fallback(
            || async { parse_stable_channel(&fetch_bounded(client, url).await?) },
            npm,
        )
        .await
    } else {
        npm().await
    }
}

fn publish(spec: &CliClientProfileSpec, version: &str) -> Result<(), ProfileRefreshError> {
    (spec.publish_version)(version).map_err(|_| ProfileRefreshError::InvalidMetadata)
}

async fn restore_cached_profile(
    spec: &CliClientProfileSpec,
    runtime: &RuntimeState,
) -> Result<(), ProfileRefreshError> {
    let Some(raw) = runtime
        .kv_get(spec.cache_key)
        .await
        .map_err(|err| ProfileRefreshError::Cache(err.to_string()))?
    else {
        return Ok(());
    };
    let cached = serde_json::from_str::<CachedProfile>(&raw)
        .map_err(|_| ProfileRefreshError::InvalidMetadata)?;
    if let Some(version) = cached_version_to_restore(&cached, &(spec.active_version)())? {
        publish(spec, &version)?;
        info!(
            event_name = "cli_client_profile_restored",
            client = spec.client,
            version = %version,
            verified_at_unix_secs = cached.verified_at_unix_secs,
            "restored cached CLI client profile"
        );
    }
    Ok(())
}

fn cached_version_to_restore(
    cached: &CachedProfile,
    active_version: &str,
) -> Result<Option<String>, ProfileRefreshError> {
    let cached_sequence = version_sequence(&cached.version)?;
    let active_sequence = version_sequence(active_version)?;
    Ok((cached_sequence > active_sequence).then(|| cached.version.clone()))
}

async fn refresh_once_with_fetch<F, Fut>(
    spec: &CliClientProfileSpec,
    runtime: &RuntimeState,
    fixed_version: Option<&str>,
    refresh_is_enabled: bool,
    fetch_latest: F,
) -> Result<String, ProfileRefreshError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<String, ProfileRefreshError>>,
{
    if let Some(version) = fixed_version {
        publish(spec, version)?;
        return Ok(version.to_owned());
    }

    if let Err(error) = restore_cached_profile(spec, runtime).await {
        // 缓存损坏或暂时不可用不应阻断官方版本检查；当前进程继续使用旧画像。
        warn!(
            event_name = "cli_client_profile_cache_restore_failed",
            client = spec.client,
            error = %error,
            "could not restore cached CLI client profile"
        );
    }
    if !refresh_is_enabled {
        return Ok((spec.active_version)());
    }

    let version = fetch_latest().await?;
    // Another publisher may have advanced shared state while the fetch awaited.
    let _ = restore_cached_profile(spec, runtime).await;
    let current = (spec.active_version)();
    if version_sequence(&version)? < version_sequence(&current)? {
        return Err(ProfileRefreshError::Rollback);
    }

    let cached = CachedProfile {
        version: version.clone(),
        verified_at_unix_secs: chrono::Utc::now().timestamp().max(0) as u64,
    };
    let serialized =
        serde_json::to_string(&cached).map_err(|_| ProfileRefreshError::InvalidMetadata)?;
    publish(spec, &version)?;
    if let Err(error) = runtime
        .kv_set(spec.cache_key, serialized, Some(PROFILE_CACHE_TTL))
        .await
    {
        // 本地画像已经完成原子替换；缓存写失败会延迟其他节点同步及下次启动的恢复。
        warn!(
            event_name = "cli_client_profile_cache_write_failed",
            client = spec.client,
            error = %error,
            "published CLI client profile locally but could not persist the cache"
        );
    }
    Ok(version)
}

async fn refresh_once(
    spec: &CliClientProfileSpec,
    runtime: &RuntimeState,
) -> Result<String, ProfileRefreshError> {
    let fixed_version = fixed_version_override(spec);
    if fixed_version.is_some() || !refresh_enabled(spec) {
        return refresh_once_with_fetch(spec, runtime, fixed_version.as_deref(), false, || async {
            Err(ProfileRefreshError::InvalidMetadata)
        })
        .await;
    }
    let _ = restore_cached_profile(spec, runtime).await;
    let lock_key = format!("aether:client-profile:refresh:{}", spec.client);
    let owner = uuid::Uuid::now_v7().to_string();
    let Some(lease) = runtime
        .lock_try_acquire(&lock_key, &owner, Duration::from_secs(120))
        .await
        .map_err(|e| ProfileRefreshError::Cache(e.to_string()))?
    else {
        return Ok((spec.active_version)());
    };
    let result = async {
        // Concurrent startups must not all query the release source. A fresh,
        // verified cache is sufficient; per-node sync never accesses the network.
        if let Ok(Some(raw)) = runtime.kv_get(spec.cache_key).await {
            if let Ok(cached) = serde_json::from_str::<CachedProfile>(&raw) {
                let now = chrono::Utc::now().timestamp().max(0) as u64;
                if now >= cached.verified_at_unix_secs
                    && now - cached.verified_at_unix_secs < spec.refresh_interval.as_secs()
                    && version_sequence(&cached.version).is_ok_and(|cached_seq| {
                        version_sequence(&(spec.active_version)())
                            .is_ok_and(|active_seq| cached_seq >= active_seq)
                    })
                {
                    restore_cached_profile(spec, runtime).await?;
                    return Ok((spec.active_version)());
                }
            }
        }
        refresh_once_with_fetch(spec, runtime, None, true, || async {
            let client = build_release_client()?;
            fetch_latest_cli_version(spec, &client).await
        })
        .await
    }
    .await;
    let _ = runtime.lock_release(&lease).await;
    result
}

pub(crate) async fn prewarm(
    spec: &CliClientProfileSpec,
    runtime: &RuntimeState,
) -> Result<String, String> {
    refresh_once(spec, runtime)
        .await
        .map_err(|err| err.to_string())
}

pub(crate) fn spawn_worker(
    spec: &'static CliClientProfileSpec,
    app: AppState,
) -> tokio::task::JoinHandle<()> {
    crate::background::task_runtime::spawn_singleton_worker(
        app,
        spec.task_key,
        move |app| async move {
            let mut interval = tokio::time::interval(spec.refresh_interval);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // 启动阶段由 prewarm 完成一次检查；后台任务只负责后续每日刷新，避免重复建连。
            interval.tick().await;
            loop {
                interval.tick().await;
                match refresh_once(spec, app.runtime_state()).await {
                    Ok(version) => info!(
                        event_name = "cli_client_profile_refreshed",
                        client = spec.client,
                        version = %version,
                        "refreshed CLI client profile"
                    ),
                    Err(error) => warn!(
                        event_name = "cli_client_profile_refresh_failed",
                        client = spec.client,
                        error = %error,
                        "keeping the previous CLI client profile after refresh failure"
                    ),
                }
            }
        },
    )
}

/// One task per process (including frontdoor-only nodes), independent of the
/// cluster singleton release checkers. Dropping the guard aborts the task.
pub struct ClientProfileSyncGuard(tokio::task::JoinHandle<()>);
impl Drop for ClientProfileSyncGuard {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn sync_cached_profile(
    spec: &CliClientProfileSpec,
    runtime: &RuntimeState,
    fixed: Option<&str>,
) -> Result<(), ProfileRefreshError> {
    if let Some(version) = fixed {
        publish(spec, version)
    } else {
        restore_cached_profile(spec, runtime).await
    }
}

pub(crate) fn spawn_cache_sync(app: AppState) -> ClientProfileSyncGuard {
    ClientProfileSyncGuard(aether_runtime_base::task::spawn_named(
        "client-profile-cache-sync",
        async move {
            let mut interval = tokio::time::interval(PROFILE_SYNC_INTERVAL);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                interval.tick().await;
                for spec in CLI_PROFILES {
                    let fixed = fixed_version_override(spec);
                    if let Err(error) =
                        sync_cached_profile(spec, app.runtime_state(), fixed.as_deref()).await
                    {
                        warn!(event_name = "cli_client_profile_cache_sync_failed", client = spec.client, error = %error,
                        "keeping the previous local client profile");
                    }
                }
            }
        },
    ))
}

#[cfg(test)]
mod tests;
