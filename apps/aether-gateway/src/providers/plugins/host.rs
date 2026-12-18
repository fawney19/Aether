//! Management client for the plugin host. Only the operations here can issue
//! host requests. The public API, binding checks and audit live in admin.
use std::sync::LazyLock;
use std::time::Duration;

use aether_provider_catalog::plugin::{valid_plugin_id, PluginRelease};
use http::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{host_base_url, host_token, TOKEN_HEADER};

const MAX_HOST_REPLY_BYTES: usize = 1024 * 1024;
const MAX_CATALOG_BYTES: usize = 8 * 1024 * 1024;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);

static CLIENT: LazyLock<Result<reqwest::Client, reqwest::Error>> = LazyLock::new(|| {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(DEFAULT_TIMEOUT)
        .build()
});

#[derive(Debug)]
pub(crate) struct HostError {
    pub status: StatusCode,
    pub detail: String,
}

impl HostError {
    fn new(status: StatusCode, detail: impl Into<String>) -> Self {
        Self {
            status,
            detail: detail.into(),
        }
    }

    fn unavailable() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "无法核验插件版本，请检查插件宿主是否在线",
        )
    }

    fn invalid() -> Self {
        Self::new(StatusCode::BAD_GATEWAY, "Invalid plugin host response")
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Install {
    pub id: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<InstallSource>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum InstallSource {
    Official,
    Registry,
    Github,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepositoryRegistration {
    pub url: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Activate {
    pub version: String,
}

#[derive(Deserialize)]
pub(crate) struct Registry {
    plugins: Vec<Plugin>,
}

#[derive(Deserialize)]
struct Plugin {
    id: String,
    active_version: Option<String>,
    versions: Vec<PluginRelease>,
}

impl Registry {
    pub fn release(&self, id: &str, version: Option<&str>) -> Option<&PluginRelease> {
        let plugin = self.plugins.iter().find(|plugin| plugin.id == id)?;
        let version = version.or(plugin.active_version.as_deref())?;
        plugin
            .versions
            .iter()
            .find(|release| release.version == version)
    }
}

pub(crate) enum HostAction<'a> {
    Installed,
    Catalog,
    Repositories,
    Version {
        id: &'a str,
        version: &'a str,
    },
    Register(RepositoryRegistration),
    Install(Install),
    Activate {
        id: &'a str,
        input: Activate,
    },
    Uninstall {
        id: &'a str,
        version: &'a str,
        require_inactive: bool,
    },
    UninstallAll {
        id: &'a str,
    },
}

pub(crate) struct HostReply {
    pub status: StatusCode,
    pub body: Option<Value>,
}

impl HostAction<'_> {
    fn destination(&self) -> (Method, String) {
        match self {
            Self::Installed => (Method::GET, "/v1/plugins".into()),
            Self::Catalog => (Method::GET, "/v1/catalog".into()),
            Self::Repositories => (Method::GET, "/v1/repositories".into()),
            Self::Version { id, version } => {
                (Method::GET, format!("/v1/plugins/{id}/versions/{version}"))
            }
            Self::Register(_) => (Method::POST, "/v1/repositories".into()),
            Self::Install(_) => (Method::POST, "/v1/plugins/install".into()),
            Self::Activate { id, .. } => (Method::POST, format!("/v1/plugins/{id}/activate")),
            Self::Uninstall { id, version, .. } => (
                Method::DELETE,
                format!("/v1/plugins/{id}/versions/{version}"),
            ),
            Self::UninstallAll { id } => (Method::DELETE, format!("/v1/plugins/{id}")),
        }
    }

    fn append_query(&self, url: &mut url::Url, query: &str) {
        for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
            let allowed = match (self, name.as_ref()) {
                (Self::Installed | Self::Catalog, "summary") => value == "true",
                (Self::Installed | Self::Catalog, "offset" | "limit") => {
                    value.parse::<u32>().is_ok()
                }
                (Self::Version { .. }, "source") => {
                    matches!(value.as_ref(), "github" | "official" | "registry")
                }
                _ => false,
            };
            if allowed {
                url.query_pairs_mut().append_pair(&name, &value);
            }
        }
    }

    pub async fn send(&self, query: Option<&str>) -> Result<HostReply, HostError> {
        let (method, path) = self.destination();
        let mut url = base_url()?;
        url.set_path(&path);
        self.append_query(&mut url, query.unwrap_or_default());
        let outbound = request(method, url)?;
        let outbound = match self {
            Self::Install(input) => outbound.json(input).timeout(Duration::from_secs(300)),
            Self::Register(input) => outbound.json(input).timeout(Duration::from_secs(60)),
            Self::Catalog => outbound.timeout(Duration::from_secs(60)),
            Self::Activate { input, .. } => outbound.json(input),
            Self::Uninstall {
                require_inactive: true,
                ..
            } => outbound.header("x-aether-plugin-require-inactive", "true"),
            _ => outbound,
        };
        let mut response = outbound.send().await.map_err(|_| {
            HostError::new(
                StatusCode::BAD_GATEWAY,
                "Provider plugin host is unreachable",
            )
        })?;
        let status = response.status();
        if status == StatusCode::NO_CONTENT {
            return Ok(HostReply { status, body: None });
        }
        if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            return Err(HostError::new(
                StatusCode::BAD_GATEWAY,
                "Plugin host rejected the gateway credentials",
            ));
        }
        if status.is_redirection() {
            return Err(HostError::new(
                StatusCode::BAD_GATEWAY,
                "Unexpected plugin host redirect",
            ));
        }
        let limit = if matches!(self, Self::Catalog) {
            MAX_CATALOG_BYTES
        } else {
            MAX_HOST_REPLY_BYTES
        };
        let bytes = read_host_body(&mut response, limit).await?;
        if !status.is_success() {
            return Err(HostError::new(
                status,
                std::str::from_utf8(&bytes).unwrap_or("Plugin operation failed"),
            ));
        }
        let body = serde_json::from_slice(&bytes).map_err(|_| HostError::invalid())?;
        Ok(HostReply {
            status,
            body: Some(body),
        })
    }
}

fn base_url() -> Result<url::Url, HostError> {
    host_base_url().map_err(|_| {
        HostError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Provider plugin host is not configured",
        )
    })
}

fn request(method: Method, url: url::Url) -> Result<reqwest::RequestBuilder, HostError> {
    let client = CLIENT.as_ref().map_err(|_| {
        HostError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Provider plugin host client unavailable",
        )
    })?;
    let token = host_token().map_err(|_| {
        HostError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Provider plugin host is not configured",
        )
    })?;
    Ok(client.request(method, url).header(TOKEN_HEADER, token))
}

pub(crate) async fn installed_plugin(
    id: &str,
    version: Option<&str>,
) -> Result<Registry, HostError> {
    if !valid_plugin_id(id) {
        return Err(HostError::new(StatusCode::BAD_REQUEST, "无效的插件 ID"));
    }
    let mut url = base_url().map_err(|_| HostError::unavailable())?;
    url.set_path(&format!("/v1/plugins/{id}/capabilities"));
    if let Some(version) = version {
        url.query_pairs_mut().append_pair("version", version);
    }
    let get = |url| async move {
        request(Method::GET, url)?
            .send()
            .await
            .map_err(|_| HostError::unavailable())
    };
    let mut response = get(url.clone()).await?;
    if response.status() == StatusCode::NOT_FOUND {
        // Hosts predating capabilities expose a single unpaginated collection.
        url.set_path("/v1/plugins");
        url.set_query(None);
        response = get(url).await?;
    }
    if !response.status().is_success() {
        return Err(HostError::unavailable());
    }
    let body = read_host_body(&mut response, MAX_HOST_REPLY_BYTES).await?;
    serde_json::from_slice(&body).map_err(|_| HostError::unavailable())
}

async fn read_host_body(
    response: &mut reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, HostError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| HostError::invalid())? {
        if chunk.len() > max_bytes - body.len() {
            return Err(HostError::invalid());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests;
