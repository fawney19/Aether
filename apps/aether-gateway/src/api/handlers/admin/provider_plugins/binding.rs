use super::{error, installed_plugin, AdminAppState, PluginError, StatusCode};
use crate::api::handlers::admin::provider::endpoints_admin::payloads::AdminProviderEndpointCreateRequest;
use crate::providers::plugins::host::Registry;
use aether_data_contracts::repository::provider_catalog::{
    ProviderKeyRoutingSummary, StoredProviderCatalogEndpoint, StoredProviderCatalogProvider,
};
use aether_provider_catalog::plugin::{
    uses_plugin_endpoint, PluginRelease as Release, BINDING_FIELD,
};
use serde_json::Value;

pub(super) fn validate_release<'a>(
    registry: &'a Registry,
    provider_type: &str,
    id: &str,
) -> Result<&'a Release, PluginError> {
    let release = registry.release(id, None).ok_or_else(|| {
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

// Only used to build native request bodies. This reserved URL is never a relay destination.
// Unbinding deactivates generated endpoints and preserves real, user-supplied URLs.
pub(crate) const MANAGED_ENDPOINT_URL: &str = "https://provider-plugin.invalid";

pub(crate) fn binding_id(provider: &StoredProviderCatalogProvider) -> Option<&str> {
    provider.config.as_ref()?.get(BINDING_FIELD)?.as_str()
}

fn check_network(proxy: Option<&Value>, fingerprint: Option<&Value>) -> Result<(), PluginError> {
    if proxy
        .is_some_and(|v| !v.is_null() && v.get("enabled").and_then(Value::as_bool) != Some(false))
        || fingerprint
            .and_then(|v| v.get("transport_profile"))
            .is_some_and(|v| !v.is_null())
    {
        return Err(network_conflict());
    }
    Ok(())
}

pub(crate) fn check_provider_network(
    provider: &StoredProviderCatalogProvider,
) -> Result<(), PluginError> {
    check_network(
        provider.proxy.as_ref(),
        provider.config.as_ref().and_then(|v| v.get("fingerprint")),
    )
}

fn network_conflict() -> PluginError {
    error(
        StatusCode::BAD_REQUEST,
        "插件负责上游连接，暂不支持额外的出站代理或传输配置，请先移除这些设置",
    )
}

pub(super) fn check_key_routing(
    provider: &StoredProviderCatalogProvider,
    key: &ProviderKeyRoutingSummary,
) -> Result<(), PluginError> {
    if provider.provider_type == "custom" && key.auto_fetch_models {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "该插件仅支持转发请求，请关闭自动获取模型并手动配置模型映射",
        ));
    }
    if key.has_proxy || key.has_transport_profile {
        return Err(network_conflict());
    }
    Ok(())
}

pub(super) async fn check_existing_keys(
    state: &AdminAppState<'_>,
    provider: &StoredProviderCatalogProvider,
) -> Result<(), PluginError> {
    let keys = state
        .active_key_routing_summaries(std::slice::from_ref(&provider.id))
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法核验提供商密钥配置"))?;
    for key in keys {
        check_key_routing(provider, &key)?;
    }
    Ok(())
}

pub(super) fn check_endpoint(
    provider: &StoredProviderCatalogProvider,
    id: &str,
    release: &Release,
    endpoint: &StoredProviderCatalogEndpoint,
) -> Result<(), PluginError> {
    if !endpoint.is_active {
        return Ok(());
    }
    let format = crate::execution::serving::normalize_api_format_alias(&endpoint.api_format);
    if !uses_plugin_endpoint(&provider.provider_type, &format) {
        return Ok(());
    }
    if !release.supports_format(&format) {
        return Err(error(
            StatusCode::CONFLICT,
            format!(
                "插件 {id}@{} 不支持原生端点 {format}，请先停用该端点或更换版本",
                release.version
            ),
        ));
    }
    check_network(endpoint.proxy.as_ref(), None)
}

async fn existing_endpoints(
    state: &AdminAppState<'_>,
    provider: &StoredProviderCatalogProvider,
) -> Result<Vec<StoredProviderCatalogEndpoint>, PluginError> {
    state
        .list_provider_catalog_endpoints_by_provider_ids(std::slice::from_ref(&provider.id))
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法读取提供商端点"))
}

pub(crate) async fn prepare_detach(
    state: &AdminAppState<'_>,
    provider: &StoredProviderCatalogProvider,
) -> Result<Vec<String>, PluginError> {
    Ok(existing_endpoints(state, provider)
        .await?
        .into_iter()
        .filter(|e| e.is_active && e.base_url.trim_end_matches('/') == MANAGED_ENDPOINT_URL)
        .map(|e| e.id)
        .collect())
}

pub(crate) async fn prepare_binding(
    state: &AdminAppState<'_>,
    provider: &StoredProviderCatalogProvider,
    id: &str,
    existing_provider: bool,
) -> Result<Vec<StoredProviderCatalogEndpoint>, PluginError> {
    check_provider_network(provider)?;
    let registry = installed_plugin(id, None).await?;
    let release = validate_release(&registry, &provider.provider_type, id)?;
    if existing_provider {
        check_existing_keys(state, provider).await?;
    }
    let endpoints = if existing_provider {
        existing_endpoints(state, provider).await?
    } else {
        vec![]
    };
    for endpoint in &endpoints {
        check_endpoint(provider, id, release, endpoint)?;
    }
    if provider.provider_type != "custom" {
        // Built-in account profiles retain their fixed endpoint templates.
        return Ok(vec![]);
    }
    let mut add = Vec::new();
    for format in &release.formats {
        if endpoints.iter().any(|e| {
            crate::execution::serving::normalize_api_format_alias(&e.api_format) == *format
        }) {
            continue;
        }
        let input = AdminProviderEndpointCreateRequest::managed(&provider.id, format);
        let endpoint = state
            .build_provider_endpoint_from_snapshot(provider, input, &endpoints)
            .map_err(|reason| error(StatusCode::BAD_REQUEST, reason))?;
        add.push(endpoint);
    }
    Ok(add)
}
