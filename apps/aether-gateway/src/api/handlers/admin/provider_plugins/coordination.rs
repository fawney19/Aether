use std::{future::Future, time::Duration};

use aether_data_contracts::repository::provider_catalog::StoredProviderCatalogProvider as Provider;

use super::{binding_id, error, AdminAppState, PluginError, StatusCode};
use crate::api::handlers::admin::shared::lease::{
    acquire_admin_lease, execute_under_admin_lease, AdminLeaseError,
};

const BINDINGS: &str = "admin:provider_plugins:mutate";
const TTL: Duration = Duration::from_secs(60);
const RENEW_INTERVAL: Duration = Duration::from_secs(15);

fn lease_error(reason: AdminLeaseError) -> PluginError {
    match reason {
        AdminLeaseError::Conflict => error(
            StatusCode::CONFLICT,
            "Another plugin or binding is being changed; retry the operation",
        ),
        AdminLeaseError::Unavailable => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Cannot coordinate plugin configuration changes",
        ),
        AdminLeaseError::Lost => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Provider plugin configuration lock lost",
        ),
    }
}

async fn with_lease<T>(
    state: &AdminAppState<'_>,
    key: &str,
    operation: impl Future<Output = T>,
) -> Result<T, PluginError> {
    // Nested provider and activation leases otherwise carry the complete
    // write future through every heartbeat and cancellation branch.
    let operation = Box::pin(operation);
    let app = state.app();
    let lease = acquire_admin_lease(app, key, TTL)
        .await
        .map_err(lease_error)?;
    execute_under_admin_lease(
        app,
        lease,
        TTL,
        RENEW_INTERVAL,
        state.with_fresh_provider_catalog(operation),
    )
    .await
    .map_err(lease_error)
}

pub(super) async fn synchronized<T>(
    state: &AdminAppState<'_>,
    operation: impl Future<Output = T>,
) -> Result<T, PluginError> {
    with_lease(state, BINDINGS, Box::pin(operation)).await
}

#[derive(Clone, Copy)]
pub(super) enum WriteTarget<'a> {
    ReplaceProvider(&'a Provider),
    EndpointOrKey,
}

/// Serialize the first binding with concurrent unbound edits. Acquire the
/// provider lease first, then the shared activation lease only when needed.
/// An unrelated provider can still be edited during a plugin activation.
pub(super) async fn with_current_provider<T>(
    state: &AdminAppState<'_>,
    original: &Provider,
    target: WriteTarget<'_>,
    operation: impl Future<Output = Result<T, PluginError>>,
) -> Result<T, PluginError> {
    let operation = Box::pin(operation);
    // A provider can change type through the admin API. Even an old snapshot
    // of a built-in provider might now refer to a bound custom provider.
    let bound = binding_id(original);
    let key = format!("admin:provider_plugins:provider:{}", original.id);
    with_lease(state, &key, async {
        let latest = state
            .read_provider_catalog_providers_by_ids(std::slice::from_ref(&original.id))
            .await
            .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "无法核验提供商配置"))?;
        let current = latest.first().is_some_and(|p| match target {
            // A full row update would also overwrite unrelated concurrent edits.
            WriteTarget::ReplaceProvider(_) => p == original,
            WriteTarget::EndpointOrKey => {
                p.provider_type == original.provider_type && binding_id(p) == bound
            }
        });
        if !current {
            return Err(error(
                StatusCode::CONFLICT,
                "提供商配置已变化，请刷新后重试",
            ));
        }
        let will_bind =
            matches!(target, WriteTarget::ReplaceProvider(p) if binding_id(p).is_some());
        if will_bind || bound.is_some() {
            synchronized(state, operation).await?
        } else {
            operation.await
        }
    })
    .await?
}
