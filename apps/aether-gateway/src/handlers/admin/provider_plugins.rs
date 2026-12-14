use aether_data_contracts::repository::provider_catalog::{
    StoredProviderCatalogEndpoint, StoredProviderCatalogProvider,
};
use axum::http::{Method, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;

use super::request::{AdminAppState, AdminRouteRequest, AdminRouteResponse};
use crate::provider_plugin::{host_base_url, host_token, valid_plugin_id as valid_id};

const MAX_HOST_REPLY_BYTES: usize = 1024 * 1024;
const MAX_CATALOG_BYTES: usize = 8 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Install {
    id: String,
    version: String,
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
struct RepositoryRegistration {
    url: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Activate {
    version: String,
}

fn valid_version(value: &str) -> bool {
    value.len() <= 64
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn error(status: StatusCode, detail: &str) -> AdminRouteResponse {
    (status, Json(json!({"detail": detail}))).into_response()
}

pub(super) async fn handle(request: AdminRouteRequest<'_>) -> AdminRouteResponse {
    if request.request_context().method() == Method::GET {
        return send(request).await;
    }
    // Installation only stages an immutable version. Activation and binding
    // changes remain serialized, while a slow download never holds the lease.
    if request.request_context().route_kind() == Some("install_plugin") {
        return send(request).await;
    }
    match synchronized(&request.state(), send(request)).await {
        Ok(response) | Err(response) => response,
    }
}

pub(super) async fn synchronized<T>(
    state: &AdminAppState<'_>,
    operation: impl std::future::Future<Output = T>,
) -> Result<T, AdminRouteResponse> {
    const TTL: Duration = Duration::from_secs(60);
    let app = state.app();
    let lease = match app
        .runtime_state()
        .lock_try_acquire(
            "admin:provider_plugins:mutate",
            app.tunnel.local_instance_id(),
            TTL,
        )
        .await
    {
        Ok(Some(lease)) => lease,
        Ok(None) => {
            return Err(error(
                StatusCode::CONFLICT,
                "Another plugin or binding is being changed; retry the operation",
            ))
        }
        Err(_) => {
            return Err(error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Cannot coordinate plugin configuration changes",
            ))
        }
    };
    super::system::execute_under_admin_lease(app, lease, TTL, Duration::from_secs(15), operation)
        .await
        .map_err(|_| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Provider plugin configuration lock lost",
            )
        })
}

#[derive(Deserialize)]
struct Registry {
    plugins: Vec<Plugin>,
}

#[derive(Deserialize)]
struct Plugin {
    id: String,
    active_version: Option<String>,
    versions: Vec<Release>,
}

#[derive(Deserialize)]
struct Release {
    version: String,
    formats: Vec<String>,
    kind: Option<String>,
    provider_type: Option<String>,
    #[serde(default)]
    provider_type_inferred: bool,
    auth: Option<PluginAuth>,
    capabilities: Option<PluginCapabilities>,
}

#[derive(Deserialize)]
struct PluginAuth {
    profile: String,
}

#[derive(Deserialize)]
struct PluginCapabilities {
    stream: bool,
    #[serde(default)]
    websocket: bool,
    #[serde(default)]
    model_discovery: bool,
    #[serde(default)]
    quota_query: bool,
}

async fn installed_plugin(id: &str, version: Option<&str>) -> Result<Registry, AdminRouteResponse> {
    let unavailable = || {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "无法核验插件版本，请检查插件宿主是否在线",
        )
    };
    if !valid_id(id) {
        return Err(error(StatusCode::BAD_REQUEST, "无效的插件 ID"));
    }
    let mut url = host_base_url().map_err(|_| unavailable())?;
    url.set_path(&format!("/v1/plugins/{id}/capabilities"));
    if let Some(version) = version {
        url.query_pairs_mut().append_pair("version", version);
    }
    let token = host_token().map_err(|_| unavailable())?;
    let client = host_client()?;
    let mut response = client
        .get(url.clone())
        .header("x-aether-plugin-token", &token)
        .send()
        .await
        .map_err(|_| unavailable())?;
    if response.status() == StatusCode::NOT_FOUND {
        // Hosts predating capabilities expose a single unpaginated collection.
        url.set_path("/v1/plugins");
        url.set_query(None);
        response = client
            .get(url)
            .header("x-aether-plugin-token", &token)
            .send()
            .await
            .map_err(|_| unavailable())?;
    }
    if !response.status().is_success() {
        return Err(unavailable());
    }
    let body = read_host_body(&mut response, MAX_HOST_REPLY_BYTES).await?;
    serde_json::from_slice(&body).map_err(|_| unavailable())
}

impl Release {
    fn supports_format(&self, format: &str) -> bool {
        self.formats.iter().any(|f| f == format)
    }

    fn check_provider_type(&self, provider_type: &str) -> Result<(), &'static str> {
        if !matches!(provider_type, "codex" | "custom") {
            return Err("Provider plugins require a custom or Codex provider");
        }
        match (self.kind.as_deref(), self.provider_type.as_deref()) {
            // Old hosts omit both fields. New hosts identify releases signed before
            // the provider type contract so existing custom and Codex bindings still work.
            (None, None) => {}
            (Some("provider"), Some(declared @ ("codex" | "custom")))
                if self.provider_type_inferred || declared == provider_type => {}
            _ => return Err("Plugin does not declare support for this provider type"),
        }
        // Old hosts may omit these fields. An inferred profile preserves legacy bindings.
        let expected = if provider_type == "codex" {
            "codex_oauth"
        } else {
            "api_key"
        };
        if !self.provider_type_inferred && self.auth.as_ref().is_some_and(|a| a.profile != expected)
        {
            return Err("Plugin authentication does not match the provider account");
        }
        if self
            .capabilities
            .as_ref()
            .is_some_and(|c| !c.stream || c.websocket || c.model_discovery || c.quota_query)
        {
            return Err("Provider plugin v1 only supports HTTP and SSE");
        }
        if self.formats.is_empty()
            || self.formats.iter().enumerate().any(|(i, format)| {
                !crate::provider_plugin::supported_relay_format(format)
                    || self.formats[..i].contains(format)
            })
        {
            return Err("Plugin must declare distinct supported native formats");
        }
        if provider_type == "codex" && !self.supports_format("openai:responses") {
            return Err("Codex requires a plugin with openai:responses support");
        }
        Ok(())
    }
}

impl Registry {
    fn plugin(&self, id: &str) -> Option<&Plugin> {
        self.plugins.iter().find(|p| p.id == id)
    }
}

impl Plugin {
    fn release(&self, version: &str) -> Option<&Release> {
        self.versions.iter().find(|v| v.version == version)
    }
}

mod binding;
pub(super) use binding::{
    binding_id, check_key_settings, check_provider_network, guard_endpoint_write, prepare_binding,
    prepare_detach, MANAGED_ENDPOINT_URL,
};

fn validate_release<'a>(
    registry: &'a Registry,
    provider_type: &str,
    id: &str,
) -> Result<&'a Release, AdminRouteResponse> {
    let release = registry
        .plugin(id)
        .and_then(|p| p.release(p.active_version.as_deref()?))
        .ok_or_else(|| {
            error(
                StatusCode::BAD_REQUEST,
                "Provider plugin is unknown or has no active version",
            )
        })?;
    release
        .check_provider_type(provider_type)
        .map_err(|message| error(StatusCode::BAD_REQUEST, message))?;
    Ok(release)
}

async fn bound_providers(
    state: &AdminAppState<'_>,
    id: &str,
) -> Result<Vec<StoredProviderCatalogProvider>, AdminRouteResponse> {
    let unavailable = || {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Cannot verify provider plugin bindings",
        )
    };
    if !state.has_provider_catalog_data_reader() {
        return Err(unavailable());
    }
    let providers = state
        .list_provider_catalog_providers(false)
        .await
        .map_err(|_| unavailable())?;
    Ok(providers
        .into_iter()
        .filter(|p| {
            p.config
                .as_ref()
                .and_then(|config| config["provider_plugin_id"].as_str())
                == Some(id)
        })
        .collect())
}

async fn verify_activation(
    state: &AdminAppState<'_>,
    id: &str,
    version: &str,
) -> Result<(), AdminRouteResponse> {
    let providers = bound_providers(state, id).await?;
    if providers.is_empty() {
        return Ok(());
    }
    let registry = installed_plugin(id, Some(version)).await?;
    let plugin = registry.plugin(id);
    let release = plugin.and_then(|p| p.release(version)).ok_or_else(|| {
        error(
            StatusCode::BAD_REQUEST,
            "Provider plugin version is not installed",
        )
    })?;
    for provider in &providers {
        release
            .check_provider_type(&provider.provider_type)
            .map_err(|reason| {
                error(
                    StatusCode::CONFLICT,
                    &format!(
                        "Cannot activate {id}@{version} for provider {}: {reason}",
                        provider.name
                    ),
                )
            })?;
        binding::check_provider_network(provider)?;
    }
    let ids: Vec<_> = providers.iter().map(|p| p.id.clone()).collect();
    let by_id: std::collections::HashMap<_, _> =
        providers.iter().map(|p| (p.id.as_str(), p)).collect();
    let keys = state
        .list_provider_catalog_key_summaries_by_provider_ids(&ids)
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法核验提供商密钥配置"))?;
    for key in keys {
        if let Some(provider) = by_id.get(key.provider_id.as_str()) {
            binding::check_key_settings(provider, &key)?;
        }
    }
    let endpoints = state
        .list_provider_catalog_endpoints_by_provider_ids(&ids)
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法核验提供商端点"))?;
    for endpoint in endpoints {
        if let Some(provider) = by_id.get(endpoint.provider_id.as_str()) {
            binding::check_endpoint(provider, id, release, &endpoint)?;
        }
    }
    Ok(())
}

fn host_client() -> Result<reqwest::Client, AdminRouteResponse> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Provider plugin host client unavailable",
            )
        })
}

async fn send(request: AdminRouteRequest<'_>) -> AdminRouteResponse {
    let context = request.request_context();
    let parts: Vec<_> = context.path().trim_end_matches('/').split('/').collect();
    let bytes = request.request_body().map_or(&[][..], |body| body.as_ref());
    let bad = || {
        error(
            StatusCode::BAD_REQUEST,
            "Invalid plugin ID, version or request",
        )
    };
    let (path, payload) = match (context.method(), parts.as_slice()) {
        (&Method::GET, ["", "api", "admin", "provider-plugins"]) => ("v1/plugins".into(), None),
        (&Method::GET, ["", "api", "admin", "provider-plugins", "catalog"]) => {
            ("v1/catalog".into(), None)
        }
        (&Method::GET, ["", "api", "admin", "provider-plugins", "repositories"]) => {
            ("v1/repositories".into(), None)
        }
        (&Method::GET, ["", "api", "admin", "provider-plugins", id, "capabilities"])
            if valid_id(id) =>
        {
            let registry = match installed_plugin(id, None).await {
                Ok(registry) => registry,
                Err(response) => return response,
            };
            let active = registry
                .plugin(id)
                .and_then(|p| p.release(p.active_version.as_deref()?));
            return Json(json!({
                "active_version": active.map(|release| &release.version),
                "formats": active.map(|release| &release.formats).cloned().unwrap_or_default()
            }))
            .into_response();
        }
        (&Method::GET, ["", "api", "admin", "provider-plugins", id, "impact"]) if valid_id(id) => {
            return match bound_providers(&request.state(), id).await {
                Ok(bound) => Json(json!({"providers": bound.iter().map(|p| {
                    json!({"id": p.id, "name": p.name, "is_active": p.is_active})
                }).collect::<Vec<_>>() }))
                .into_response(),
                Err(err) => err,
            };
        }
        (&Method::GET, ["", "api", "admin", "provider-plugins", id, "versions", version])
            if valid_id(id) && valid_version(version) =>
        {
            (format!("v1/plugins/{id}/versions/{version}"), None)
        }
        (&Method::POST, ["", "api", "admin", "provider-plugins", "repositories"]) => {
            let Ok(input) = serde_json::from_slice::<RepositoryRegistration>(bytes) else {
                return error(StatusCode::BAD_REQUEST, "Expected a repository URL");
            };
            ("v1/repositories".into(), Some(json!(input)))
        }
        (&Method::POST, ["", "api", "admin", "provider-plugins", "install"]) => {
            let Ok(input) = serde_json::from_slice::<Install>(bytes) else {
                return bad();
            };
            if !valid_id(&input.id) || !valid_version(&input.version) {
                return bad();
            }
            ("v1/plugins/install".into(), Some(json!(input)))
        }
        (&Method::POST, ["", "api", "admin", "provider-plugins", id, "activate"])
            if valid_id(id) =>
        {
            let Ok(input) = serde_json::from_slice::<Activate>(bytes) else {
                return bad();
            };
            if !valid_version(&input.version) {
                return bad();
            }
            if let Err(response) = verify_activation(&request.state(), id, &input.version).await {
                return response;
            }
            (format!("v1/plugins/{id}/activate"), Some(json!(input)))
        }
        (&Method::DELETE, ["", "api", "admin", "provider-plugins", id, "versions", version])
            if valid_id(id) && valid_version(version) =>
        {
            (format!("v1/plugins/{id}/versions/{version}"), None)
        }
        (&Method::DELETE, ["", "api", "admin", "provider-plugins", id]) if valid_id(id) => {
            (format!("v1/plugins/{id}"), None)
        }
        _ => return bad(),
    };
    let mut require_inactive = false;
    if context.method() == Method::DELETE {
        let providers = match bound_providers(&request.state(), parts[4]).await {
            Ok(providers) => providers,
            Err(response) => return response,
        };
        if let Some(provider) = providers.first() {
            if context.route_kind() == Some("uninstall_plugin_all_versions") {
                return error(
                    StatusCode::CONFLICT,
                    &format!(
                        "Unbind plugin {} from provider {} before uninstalling it",
                        parts[4], provider.name
                    ),
                );
            }
            // For a version-specific uninstall the host checks its active version under its lock.
            require_inactive = true;
        }
    }
    let (Ok(mut url), Ok(token)) = (host_base_url(), host_token()) else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Provider plugin host is not configured",
        );
    };
    url.set_path(&path);
    if matches!(path.as_str(), "v1/plugins" | "v1/catalog") {
        for (name, value) in
            url::form_urlencoded::parse(context.query_string().unwrap_or_default().as_bytes())
        {
            match name.as_ref() {
                "summary" if value == "true" => {
                    url.query_pairs_mut().append_pair("summary", "true");
                }
                "offset" | "limit" if value.parse::<u32>().is_ok() => {
                    url.query_pairs_mut().append_pair(&name, &value);
                }
                _ => {}
            }
        }
    } else if context.route_kind() == Some("plugin_version_details") {
        for (name, value) in
            url::form_urlencoded::parse(context.query_string().unwrap_or_default().as_bytes())
        {
            if name == "source" && matches!(value.as_ref(), "github" | "official" | "registry") {
                url.query_pairs_mut().append_pair("source", &value);
            }
        }
    }
    let client = match host_client() {
        Ok(c) => c,
        Err(error) => return error,
    };
    let mut outbound = client
        .request(context.method().clone(), url)
        .header("x-aether-plugin-token", token);
    if context.route_kind() == Some("install_plugin") {
        outbound = outbound.timeout(Duration::from_secs(300));
    } else if matches!(
        context.route_kind(),
        Some("list_plugin_catalog" | "register_plugin_repository")
    ) {
        outbound = outbound.timeout(Duration::from_secs(60));
    }
    if require_inactive {
        outbound = outbound.header("x-aether-plugin-require-inactive", "true");
    }
    if let Some(value) = payload.as_ref() {
        outbound = outbound.json(value);
    }
    let Ok(mut response) = outbound.send().await else {
        return error(
            StatusCode::BAD_GATEWAY,
            "Provider plugin host is unreachable",
        );
    };
    let status = response.status();
    if status == StatusCode::NO_CONTENT {
        let action = match context.route_kind() {
            Some("install_plugin") => "install_plugin",
            Some("activate_plugin") => "activate_plugin",
            Some("uninstall_plugin") => "uninstall_plugin",
            Some("uninstall_plugin_all_versions") => "uninstall_plugin_all_versions",
            _ => return status.into_response(),
        };
        let id = if action == "install_plugin" {
            payload
                .as_ref()
                .and_then(|value| value["id"].as_str())
                .unwrap_or_default()
        } else {
            parts.get(4).copied().unwrap_or_default()
        };
        return super::shared::attach_admin_audit_response(
            status.into_response(),
            "admin_provider_plugin_changed",
            action,
            "provider_plugin",
            id,
        );
    }
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return error(
            StatusCode::BAD_GATEWAY,
            "Plugin host rejected the gateway credentials",
        );
    }
    if status.is_redirection() {
        return error(StatusCode::BAD_GATEWAY, "Unexpected plugin host redirect");
    }
    let response_limit = if path == "v1/catalog" {
        MAX_CATALOG_BYTES
    } else {
        MAX_HOST_REPLY_BYTES
    };
    let body = match read_host_body(&mut response, response_limit).await {
        Ok(body) => body,
        Err(err) => return err,
    };
    if !status.is_success() {
        return error(
            status,
            std::str::from_utf8(&body).unwrap_or("Plugin operation failed"),
        );
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error(StatusCode::BAD_GATEWAY, "Invalid plugin host response");
    };
    let response = (status, Json(value)).into_response();
    if context.route_kind() == Some("register_plugin_repository") {
        let repository = payload
            .as_ref()
            .and_then(|v| v["url"].as_str())
            .unwrap_or_default();
        return super::shared::attach_admin_audit_response(
            response,
            "admin_provider_plugin_changed",
            "register_plugin_repository",
            "plugin_repository",
            repository,
        );
    }
    response
}

async fn read_host_body(
    response: &mut reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, AdminRouteResponse> {
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) if chunk.len() <= max_bytes - body.len() => {
                body.extend_from_slice(&chunk)
            }
            Ok(None) => return Ok(body),
            _ => {
                return Err(error(
                    StatusCode::BAD_GATEWAY,
                    "Invalid plugin host response",
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_install_only_forwards_a_recognized_source() {
        let staged = json!({"id":"example","version":"1.0.0"});
        let decoded: Install = serde_json::from_value(staged.clone()).unwrap();
        assert_eq!(json!(decoded), staged);
        let registry = json!({"id":"example","version":"1.0.0","source":"registry"});
        let decoded: Install = serde_json::from_value(registry.clone()).unwrap();
        assert_eq!(json!(decoded), registry);
        assert!(serde_json::from_value::<Install>(
            json!({"id":"example","version":"1.0.0","source":"https://unknown.example"})
        )
        .is_err());
    }

    #[tokio::test]
    async fn provider_plugin_repository_routes_forward_host_contract() {
        use crate::audit::AdminAuditEvent;
        use crate::control::{classify_control_route, GatewayPublicRequestContext};
        use axum::body::{to_bytes, Bytes};
        use axum::http::HeaderMap;
        use axum::routing::{get, post};
        use axum::Router;
        use serde_json::Value;

        const REPO: &str = "https://github.com/test-provider/test-plugin";
        let listener = crate::test_support::bind_loopback_listener().await.unwrap();
        let address = listener.local_addr().unwrap();
        let url = url::Url::parse(&format!("http://{address}/")).unwrap();
        let _host = crate::provider_plugin::test_host(&url, "plugin-admin-test").await;
        let host = Router::new()
            .route(
                "/v1/repositories",
                get(|| async { Json(json!({"repositories": [{"url": REPO, "id": "sample"}]})) })
                    .post(|headers: HeaderMap, Json(body): Json<Value>| async move {
                        assert_eq!(headers["x-aether-plugin-token"], "plugin-admin-test");
                        if body == json!({"url": REPO}) {
                            (StatusCode::CREATED, Json(json!({"url": REPO}))).into_response()
                        } else {
                            (
                                StatusCode::UNPROCESSABLE_ENTITY,
                                "Invalid GitHub repository URL",
                            )
                                .into_response()
                        }
                    }),
            )
            .route(
                "/v1/plugins/install",
                post(|Json(body): Json<Value>| async move {
                    let expected_source = match body["id"].as_str() {
                        Some("sample") => "github",
                        Some("approved") => "official",
                        _ => panic!("unexpected plugin"),
                    };
                    assert_eq!(body["version"], "1.2.3");
                    assert_eq!(body["source"], expected_source);
                    StatusCode::NO_CONTENT
                }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, host).await.unwrap() });
        let app = crate::AppState::new().unwrap();
        let headers = HeaderMap::new();
        for (method, suffix, body, status, expected) in [
            (
                Method::GET,
                "repositories",
                None,
                StatusCode::OK,
                Some(json!({"repositories": [{"url": REPO, "id": "sample"}]})),
            ),
            (
                Method::POST,
                "repositories",
                Some(json!({"url":REPO})),
                StatusCode::CREATED,
                Some(json!({"url":REPO})),
            ),
            (
                Method::POST,
                "repositories",
                Some(json!({"url":"invalid"})),
                StatusCode::UNPROCESSABLE_ENTITY,
                Some(json!({"detail":"Invalid GitHub repository URL"})),
            ),
            (
                Method::POST,
                "install",
                Some(json!({"id":"sample","version":"1.2.3","source":"github"})),
                StatusCode::NO_CONTENT,
                None,
            ),
            (
                Method::POST,
                "install",
                Some(json!({"id":"approved","version":"1.2.3","source":"official"})),
                StatusCode::NO_CONTENT,
                None,
            ),
        ] {
            let uri = format!("/api/admin/provider-plugins/{suffix}")
                .parse()
                .unwrap();
            let context = GatewayPublicRequestContext::from_request_parts(
                "test",
                &method,
                &uri,
                &headers,
                classify_control_route(&method, &uri, &headers),
            );
            let bytes = body.map(|v| Bytes::from(v.to_string()));
            let request =
                AdminRouteRequest::new(&app, &context, &address, &headers, bytes.as_ref());
            let response = handle(request).await;
            assert_eq!(response.status(), status);
            if status == StatusCode::CREATED {
                let event = response.extensions().get::<AdminAuditEvent>().unwrap();
                assert_eq!(event.action, "register_plugin_repository");
                assert_eq!(event.target_id, REPO);
            }
            if let Some(expected) = expected {
                let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
                assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), expected);
            }
        }
        server.abort();
    }

    #[test]
    fn plugin_binding_requires_an_active_compatible_release() {
        let registry: Registry = serde_json::from_value(json!({"plugins": [
            {"id":"chat","active_version":"1","versions":[{"version":"1","formats":["openai:chat"]}]},
            {"id":"codex","active_version":"2","versions":[{"version":"2","formats":["openai:responses"]}]},
            {"id":"generic","active_version":"1","versions":[{"version":"1","formats":["openai:responses"],"kind":"provider","provider_type":"custom","provider_type_inferred":true}]},
            {"id":"legacy-codex","active_version":"1","versions":[{"version":"1","formats":["openai:responses"],"kind":"provider","provider_type":"codex","provider_type_inferred":true}]},
            {"id":"declared-codex","active_version":"1","versions":[{"version":"1","formats":["openai:responses"],"kind":"provider","provider_type":"codex"}]},
            {"id":"declared-custom","active_version":"1","versions":[{"version":"1","formats":["openai:responses"],"kind":"provider","provider_type":"custom"}]},
            {"id":"bad-auth","active_version":"1","versions":[{"version":"1","formats":["openai:chat"],"kind":"provider","provider_type":"custom","auth":{"profile":"codex_oauth"}}]},
            {"id":"bad-feature","active_version":"1","versions":[{"version":"1","formats":["openai:chat"],"capabilities":{"stream":true,"websocket":true}}]},
            {"id":"empty","active_version":"1","versions":[{"version":"1","formats":[]}]},
            {"id":"wrong-kind","active_version":"1","versions":[{"version":"1","formats":["openai:responses"],"kind":"future-plugin","provider_type":"custom"}]},
            {"id":"incomplete","active_version":"1","versions":[{"version":"1","formats":["openai:responses"],"provider_type":"custom"}]},
            {"id":"staged","active_version":null,"versions":[{"version":"1","formats":["openai:responses"]}]}
        ]})).unwrap();
        for (kind, id, ok) in [
            ("custom", "chat", true),
            ("codex", "codex", true),
            ("custom", "codex", true),
            ("codex", "generic", true),
            ("custom", "legacy-codex", true),
            ("codex", "declared-codex", true),
            ("custom", "declared-codex", false),
            ("codex", "declared-custom", false),
            ("custom", "declared-custom", true),
            ("custom", "bad-auth", false),
            ("custom", "bad-feature", false),
            ("custom", "empty", false),
            ("custom", "wrong-kind", false),
            ("custom", "incomplete", false),
            ("vertex_ai", "chat", false),
            ("codex", "chat", false),
            ("custom", "staged", false),
            ("custom", "unknown", false),
        ] {
            assert_eq!(validate_release(&registry, kind, id).is_ok(), ok);
        }
    }

    #[tokio::test]
    async fn activating_a_release_checks_bound_provider_types_and_enabled_native_formats() {
        use crate::control::{classify_control_route, GatewayPublicRequestContext};
        use crate::data::GatewayDataState;
        use aether_data::repository::provider_catalog::InMemoryProviderCatalogReadRepository;
        use aether_data_contracts::repository::provider_catalog::StoredProviderCatalogEndpoint;
        use axum::{
            body::Bytes,
            http::HeaderMap,
            routing::{get, post},
            Router,
        };
        use std::sync::Arc;

        let listener = crate::test_support::bind_loopback_listener().await.unwrap();
        let address = listener.local_addr().unwrap();
        let url = url::Url::parse(&format!("http://{address}/")).unwrap();
        let _host = crate::provider_plugin::test_host(&url, "test").await;
        let host = Router::new()
            .route("/v1/plugins", get(|| async {
                Json(json!({"plugins":[{"id":"sample","active_version":"1","versions":[
                    {"version":"1","formats":["openai:responses"]},
                    {"version":"2","kind":"provider","provider_type":"codex","formats":["openai:responses"]},
                    {"version":"3","kind":"provider","provider_type":"custom","formats":["openai:chat"]},
                    {"version":"4","kind":"provider","provider_type":"custom","formats":["openai:responses"]}
                ]}]}))
            }))
            .route("/v1/plugins/sample/activate", post(|Json(input): Json<Activate>| async move {
                assert!(matches!(input.version.as_str(), "1" | "4"));
                StatusCode::NO_CONTENT
            }));
        let server = tokio::spawn(async move { axum::serve(listener, host).await.unwrap() });
        let mut provider = StoredProviderCatalogProvider::new(
            "p".into(),
            "Existing".into(),
            None,
            "custom".into(),
        )
        .unwrap();
        provider.config = Some(json!({"provider_plugin_id":"sample"}));
        let endpoints = [
            ("responses", "openai:responses", true),
            ("messages", "claude:messages", false),
        ]
        .into_iter()
        .map(|(id, format, active)| {
            StoredProviderCatalogEndpoint::new(
                id.into(),
                provider.id.clone(),
                format.into(),
                None,
                None,
                active,
            )
            .unwrap()
        })
        .collect();
        let data = GatewayDataState::with_provider_catalog_repository_for_tests(Arc::new(
            InMemoryProviderCatalogReadRepository::seed(vec![provider], endpoints, vec![]),
        ));
        let app = crate::AppState::new()
            .unwrap()
            .with_data_state_for_tests(data);
        let uri = "/api/admin/provider-plugins/sample/activate"
            .parse()
            .unwrap();
        let headers = HeaderMap::new();
        let context = GatewayPublicRequestContext::from_request_parts(
            "test",
            &Method::POST,
            &uri,
            &headers,
            classify_control_route(&Method::POST, &uri, &headers),
        );
        for (version, expected) in [
            ("1", StatusCode::NO_CONTENT),
            ("2", StatusCode::CONFLICT),
            ("3", StatusCode::CONFLICT),
            ("4", StatusCode::NO_CONTENT),
        ] {
            let input = Bytes::from(json!({"version":version}).to_string());
            let request = AdminRouteRequest::new(&app, &context, &address, &headers, Some(&input));
            assert_eq!(handle(request).await.status(), expected, "{version}");
        }
        server.abort();
    }

    #[tokio::test]
    async fn whole_plugin_uninstall_rejects_a_binding_even_on_an_inactive_provider() {
        use crate::control::{classify_control_route, GatewayPublicRequestContext};
        use crate::data::GatewayDataState;
        use aether_data::repository::provider_catalog::InMemoryProviderCatalogReadRepository;
        use aether_data_contracts::repository::provider_catalog::{
            StoredProviderCatalogEndpoint, StoredProviderCatalogProvider,
        };
        use std::sync::Arc;

        let mut provider = StoredProviderCatalogProvider::new(
            "provider-x".into(),
            "Example".into(),
            None,
            "custom".into(),
        )
        .unwrap();
        provider.config = Some(json!({"provider_plugin_id": "weather"}));
        provider.is_active = false;
        let data = GatewayDataState::with_provider_catalog_repository_for_tests(Arc::new(
            InMemoryProviderCatalogReadRepository::seed(vec![provider], vec![], vec![]),
        ));
        let app = crate::AppState::new()
            .unwrap()
            .with_data_state_for_tests(data);
        let uri = "/api/admin/provider-plugins/weather".parse().unwrap();
        let headers = axum::http::HeaderMap::new();
        let context = GatewayPublicRequestContext::from_request_parts(
            "test",
            &Method::DELETE,
            &uri,
            &headers,
            classify_control_route(&Method::DELETE, &uri, &headers),
        );
        let address = "127.0.0.1:3000".parse().unwrap();
        let request = AdminRouteRequest::new(&app, &context, &address, &headers, None);
        assert_eq!(handle(request).await.status(), StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn provider_plugin_deletion_and_binding_use_exclusive_mutation_lease() {
        let app = crate::AppState::new().unwrap();
        let state = AdminAppState::new(&app);
        let nested = synchronized(&state, synchronized(&state, async {}))
            .await
            .unwrap();
        assert_eq!(nested.unwrap_err().status(), StatusCode::CONFLICT);
        assert!(synchronized(&state, async {}).await.is_ok());
    }
}
