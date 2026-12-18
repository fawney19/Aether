use super::binding::{binding_id, check_endpoint, check_key_routing, check_provider_network};
use super::{error, installed_plugin, AdminAppState, PluginError, StatusCode};
use aether_data_contracts::repository::provider_catalog::StoredProviderCatalogProvider;

pub(super) async fn bound_providers(
    state: &AdminAppState<'_>,
    id: &str,
) -> Result<Vec<StoredProviderCatalogProvider>, PluginError> {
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
        .with_fresh_provider_catalog(state.list_provider_catalog_providers(false))
        .await
        .map_err(|_| unavailable())?;
    Ok(providers
        .into_iter()
        .filter(|p| binding_id(p) == Some(id))
        .collect())
}

pub(super) async fn verify_activation(
    state: &AdminAppState<'_>,
    id: &str,
    version: &str,
) -> Result<(), PluginError> {
    let providers = bound_providers(state, id).await?;
    if providers.is_empty() {
        return Ok(());
    }
    let registry = installed_plugin(id, Some(version)).await?;
    let release = registry.release(id, Some(version)).ok_or_else(|| {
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
                    format!(
                        "Cannot activate {id}@{version} for provider {}: {reason}",
                        provider.name
                    ),
                )
            })?;
        check_provider_network(provider)?;
    }
    let ids: Vec<_> = providers.iter().map(|p| p.id.clone()).collect();
    let by_id: std::collections::HashMap<_, _> =
        providers.iter().map(|p| (p.id.as_str(), p)).collect();
    let keys = state
        .active_key_routing_summaries(&ids)
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法核验提供商密钥配置"))?;
    for key in keys {
        if let Some(provider) = by_id.get(key.provider_id.as_str()) {
            check_key_routing(provider, &key)?;
        }
    }
    let endpoints = state
        .list_provider_catalog_endpoints_by_provider_ids(&ids)
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法核验提供商端点"))?;
    for endpoint in endpoints {
        if let Some(provider) = by_id.get(endpoint.provider_id.as_str()) {
            check_endpoint(provider, id, release, &endpoint)?;
        }
    }
    Ok(())
}
