//! Coordinate the provider, endpoint and key write paths with activation.
//! The caller owns its response and post-write effects. Only the actual write
//! and the checks that must remain valid for it run under a lease.
use std::future::Future;

use aether_data_contracts::repository::provider_catalog::{
    ProviderKeyRoutingSummary, StoredProviderCatalogEndpoint as Endpoint,
    StoredProviderCatalogKey as Key, StoredProviderCatalogProvider as Provider,
};
use aether_provider_catalog::plugin::uses_plugin_endpoint;

use super::binding::{
    binding_id, check_endpoint, check_key_routing, check_provider_network, prepare_binding,
    prepare_detach, validate_release, MANAGED_ENDPOINT_URL,
};
use super::coordination::{synchronized, with_current_provider, WriteTarget};
use super::{error, installed_plugin, AdminAppState, PluginError, StatusCode};
use crate::data::repositories::ProviderCatalogMutation;
use crate::GatewayError;

type SavedProvider = Result<Option<Provider>, GatewayError>;

pub(crate) async fn create_provider(
    state: &AdminAppState<'_>,
    provider: &Provider,
    shift: Option<i32>,
    group: Option<&str>,
) -> Result<SavedProvider, PluginError> {
    let create = async {
        match group {
            Some(group) => {
                state
                    .create_provider_catalog_provider_in_routing_group(provider, shift, group)
                    .await
            }
            None => {
                state
                    .create_provider_catalog_provider(provider, shift)
                    .await
            }
        }
    };
    let Some(id) = binding_id(provider) else {
        return Ok(create.await);
    };
    synchronized(state, async {
        let endpoints = prepare_binding(state, provider, id, false).await?;
        Ok(if endpoints.is_empty() {
            create.await
        } else {
            state
                .save_provider_with_endpoints(
                    provider,
                    ProviderCatalogMutation::Create {
                        shift_existing_priorities_from: shift,
                        routing_group_id: group,
                    },
                    &endpoints,
                )
                .await
        })
    })
    .await?
}

pub(crate) async fn update_provider(
    state: &AdminAppState<'_>,
    original: &Provider,
    provider: &Provider,
) -> Result<SavedProvider, PluginError> {
    let previous = binding_id(original);
    let next = binding_id(provider);
    let changed = previous != next || original.provider_type != provider.provider_type;
    with_current_provider(
        state,
        original,
        WriteTarget::ReplaceProvider(provider),
        async {
            let mut add = Vec::new();
            let mut disable = Vec::new();
            match next {
                Some(id) if changed => add = prepare_binding(state, provider, id, true).await?,
                Some(_) => check_provider_network(provider)?,
                None if previous.is_some() => disable = prepare_detach(state, original).await?,
                None => {}
            }
            Ok(if add.is_empty() && disable.is_empty() {
                state.update_provider_catalog_provider(provider).await
            } else {
                state
                    .save_provider_with_endpoints(
                        provider,
                        ProviderCatalogMutation::Update {
                            disable_endpoint_ids: &disable,
                        },
                        &add,
                    )
                    .await
            })
        },
    )
    .await
}

pub(crate) async fn guard_endpoint_write<T>(
    state: &AdminAppState<'_>,
    provider: &Provider,
    endpoint: &Endpoint,
    write: impl Future<Output = T>,
) -> Result<T, PluginError> {
    with_current_provider(state, provider, WriteTarget::EndpointOrKey, async {
        if endpoint.is_active {
            let format =
                crate::execution::serving::normalize_api_format_alias(&endpoint.api_format);
            match binding_id(provider) {
                Some(id) if uses_plugin_endpoint(&provider.provider_type, &format) => {
                    let registry = installed_plugin(id, None).await?;
                    let release = validate_release(&registry, &provider.provider_type, id)?;
                    check_endpoint(provider, id, release, endpoint)?;
                }
                None if endpoint.base_url.trim_end_matches('/') == MANAGED_ENDPOINT_URL => {
                    return Err(error(
                        StatusCode::BAD_REQUEST,
                        "请先选择插件或填写真实上游地址",
                    ));
                }
                _ => {}
            }
        }
        Ok(write.await)
    })
    .await
}

pub(crate) async fn guard_key_write<T>(
    state: &AdminAppState<'_>,
    provider: &Provider,
    keys: &[Key],
    write: impl Future<Output = T>,
) -> Result<T, PluginError> {
    // A disabled key or a change that is valid under every binding cannot
    // introduce a new conflict, even while a first binding is being added.
    let summaries = ProviderKeyRoutingSummary::aggregate(keys);
    if !summaries
        .iter()
        .any(|s| s.auto_fetch_models || s.has_proxy || s.has_transport_profile)
    {
        return Ok(write.await);
    }
    with_current_provider(state, provider, WriteTarget::EndpointOrKey, async {
        if binding_id(provider).is_some() {
            for summary in &summaries {
                check_key_routing(provider, summary)?;
            }
        }
        Ok(write.await)
    })
    .await
}
