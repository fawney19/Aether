use super::{
    error, installed_plugin, synchronized, validate_release, AdminAppState, AdminRouteResponse,
    Release, StatusCode, StoredProviderCatalogEndpoint, StoredProviderCatalogProvider,
};
use crate::handlers::admin::provider::endpoints_admin::payloads::AdminProviderEndpointCreateRequest;
use aether_data_contracts::repository::provider_catalog::StoredProviderCatalogKey;
use serde_json::{json, Value};

// Only used to build native request bodies. This reserved URL is never a relay destination.
// Unbinding deactivates generated endpoints and preserves real, user-supplied URLs.
pub(crate) const MANAGED_ENDPOINT_URL: &str = "https://provider-plugin.invalid";

pub(crate) fn binding_id(provider: &StoredProviderCatalogProvider) -> Option<&str> {
    provider
        .config
        .as_ref()?
        .get("provider_plugin_id")?
        .as_str()
}

fn check_network(
    proxy: Option<&Value>,
    fingerprint: Option<&Value>,
) -> Result<(), AdminRouteResponse> {
    if proxy
        .is_some_and(|v| !v.is_null() && v.get("enabled").and_then(Value::as_bool) != Some(false))
        || fingerprint
            .and_then(|v| v.get("transport_profile"))
            .is_some_and(|v| !v.is_null())
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "插件负责上游连接，暂不支持额外的出站代理或传输配置，请先移除这些设置",
        ));
    }
    Ok(())
}

pub(crate) fn check_provider_network(
    provider: &StoredProviderCatalogProvider,
) -> Result<(), AdminRouteResponse> {
    check_network(
        provider.proxy.as_ref(),
        provider.config.as_ref().and_then(|v| v.get("fingerprint")),
    )
}

pub(crate) fn check_key_settings(
    provider: &StoredProviderCatalogProvider,
    key: &StoredProviderCatalogKey,
) -> Result<(), AdminRouteResponse> {
    if binding_id(provider).is_some() && key.is_active {
        if provider.provider_type == "custom" && key.auto_fetch_models {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "该插件仅支持转发请求，请关闭自动获取模型并手动配置模型映射",
            ));
        }
        check_network(key.proxy.as_ref(), key.fingerprint.as_ref())?;
    }
    Ok(())
}

pub(super) async fn check_existing_keys(
    state: &AdminAppState<'_>,
    provider: &StoredProviderCatalogProvider,
) -> Result<(), AdminRouteResponse> {
    let keys = state
        .list_provider_catalog_key_summaries_by_provider_ids(std::slice::from_ref(&provider.id))
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法核验提供商密钥配置"))?;
    for key in keys {
        check_key_settings(provider, &key)?;
    }
    Ok(())
}

pub(super) fn check_endpoint(
    provider: &StoredProviderCatalogProvider,
    id: &str,
    release: &Release,
    endpoint: &StoredProviderCatalogEndpoint,
) -> Result<(), AdminRouteResponse> {
    if !endpoint.is_active {
        return Ok(());
    }
    let format = crate::ai_serving::normalize_api_format_alias(&endpoint.api_format);
    if provider.provider_type == "codex" && format != "openai:responses" {
        return Ok(());
    }
    if !crate::provider_plugin::supported_relay_format(&format) || !release.supports_format(&format)
    {
        return Err(error(
            StatusCode::CONFLICT,
            &format!(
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
) -> Result<Vec<StoredProviderCatalogEndpoint>, AdminRouteResponse> {
    state
        .list_provider_catalog_endpoints_by_provider_ids(std::slice::from_ref(&provider.id))
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法读取提供商端点"))
}

pub(crate) async fn prepare_detach(
    state: &AdminAppState<'_>,
    provider: &StoredProviderCatalogProvider,
) -> Result<Vec<String>, AdminRouteResponse> {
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
) -> Result<Vec<StoredProviderCatalogEndpoint>, AdminRouteResponse> {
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
        if endpoints
            .iter()
            .any(|e| crate::ai_serving::normalize_api_format_alias(&e.api_format) == *format)
        {
            continue;
        }
        let input = serde_json::from_value::<AdminProviderEndpointCreateRequest>(json!({
            "provider_id": provider.id, "api_format": format, "base_url": MANAGED_ENDPOINT_URL
        }))
        .map_err(|_| error(StatusCode::BAD_REQUEST, "无法生成插件端点"))?;
        let endpoint = state
            .build_admin_create_provider_endpoint_record(provider, input)
            .await
            .map_err(|reason| error(StatusCode::BAD_REQUEST, &reason))?;
        add.push(endpoint);
    }
    Ok(add)
}

/// Re-read the selected binding under the same lease as activation and provider writes.
pub(crate) async fn guard_endpoint_write<T>(
    state: &AdminAppState<'_>,
    provider: &StoredProviderCatalogProvider,
    endpoint: &StoredProviderCatalogEndpoint,
    write: impl std::future::Future<Output = T>,
) -> Result<T, AdminRouteResponse> {
    let Some(id) = binding_id(provider) else {
        if endpoint.is_active && endpoint.base_url.trim_end_matches('/') == MANAGED_ENDPOINT_URL {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "请先选择插件或填写真实上游地址",
            ));
        }
        return Ok(write.await);
    };
    synchronized(state, async {
        let latest = state
            .read_provider_catalog_providers_by_ids(std::slice::from_ref(&provider.id))
            .await
            .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法核验提供商配置"))?;
        if latest.first().and_then(binding_id) != Some(id) {
            return Err(error(
                StatusCode::CONFLICT,
                "提供商绑定已变化，请刷新后重试",
            ));
        }
        if endpoint.is_active
            && (provider.provider_type == "custom"
                || crate::ai_serving::normalize_api_format_alias(&endpoint.api_format)
                    == "openai:responses")
        {
            let registry = installed_plugin(id, None).await?;
            let release = validate_release(&registry, &provider.provider_type, id)?;
            check_endpoint(provider, id, release, endpoint)?;
        }
        Ok(write.await)
    })
    .await?
}
