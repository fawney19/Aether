//! Plugin administration. Decode the classified route once, validate its
//! input, apply binding rules and attach audit metadata to successful writes.
mod activation;
mod binding;
mod coordination;
#[cfg(test)]
mod tests;
mod writes;

use aether_gateway_control::provider_plugins::PluginRoute;
use aether_provider_catalog::plugin::{valid_plugin_id, valid_version};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use serde_json::json;

use super::request::{AdminAppState, AdminRouteRequest, AdminRouteResponse};
use crate::providers::plugins::host::{
    self, Activate, HostAction, HostError, Install, Registry, RepositoryRegistration,
};
use activation::{bound_providers, verify_activation};
pub(super) use binding::{binding_id, MANAGED_ENDPOINT_URL};
use coordination::synchronized;
pub(super) use writes::{create_provider, guard_endpoint_write, guard_key_write, update_provider};

#[derive(Debug)]
pub(super) struct PluginError {
    status: StatusCode,
    pub(super) detail: String,
}

impl IntoResponse for PluginError {
    fn into_response(self) -> AdminRouteResponse {
        (self.status, Json(json!({"detail": self.detail}))).into_response()
    }
}

impl From<HostError> for PluginError {
    fn from(err: HostError) -> Self {
        Self {
            status: err.status,
            detail: err.detail,
        }
    }
}

fn error(status: StatusCode, detail: impl Into<String>) -> PluginError {
    PluginError {
        status,
        detail: detail.into(),
    }
}

fn bad_request() -> PluginError {
    error(
        StatusCode::BAD_REQUEST,
        "Invalid plugin ID, version or request",
    )
}

async fn installed_plugin(id: &str, version: Option<&str>) -> Result<Registry, PluginError> {
    host::installed_plugin(id, version)
        .await
        .map_err(Into::into)
}

pub(super) async fn handle(request: AdminRouteRequest<'_>) -> AdminRouteResponse {
    let context = request.request_context();
    let Some(route) = PluginRoute::parse(context.method(), context.path()) else {
        return bad_request().into_response();
    };
    if context.route_kind() != Some(route.kind()) {
        return bad_request().into_response();
    }
    // Installing an immutable version or registering a repository never
    // changes traffic. Let those downloads finish outside the binding lease.
    let operation = dispatch(request, route);
    let result = if route.requires_binding_lock() {
        synchronized(&request.state(), operation)
            .await
            .and_then(|result| result)
    } else {
        operation.await
    };
    result.unwrap_or_else(IntoResponse::into_response)
}

async fn dispatch(
    request: AdminRouteRequest<'_>,
    route: PluginRoute<'_>,
) -> Result<AdminRouteResponse, PluginError> {
    let state = request.state();
    let bytes = request.request_body().map_or(&[][..], |body| body.as_ref());
    let action = match route {
        PluginRoute::Installed => HostAction::Installed,
        PluginRoute::Catalog => HostAction::Catalog,
        PluginRoute::Repositories => HostAction::Repositories,
        PluginRoute::Capabilities { id } if valid_plugin_id(id) => {
            let registry = installed_plugin(id, None).await?;
            let active = registry.release(id, None);
            return Ok(Json(json!({
                "active_version": active.map(|release| &release.version),
                "formats": active.map(|release| release.formats.as_slice()).unwrap_or_default()
            }))
            .into_response());
        }
        PluginRoute::Impact { id } if valid_plugin_id(id) => {
            let bound = bound_providers(&state, id).await?;
            return Ok(Json(json!({"providers": bound.iter().map(|p| {
                json!({"id": p.id, "name": p.name, "is_active": p.is_active})
            }).collect::<Vec<_>>() }))
            .into_response());
        }
        PluginRoute::Version { id, version } if valid_plugin_id(id) && valid_version(version) => {
            HostAction::Version { id, version }
        }
        PluginRoute::Register => {
            let input = serde_json::from_slice::<RepositoryRegistration>(bytes)
                .map_err(|_| error(StatusCode::BAD_REQUEST, "Expected a repository URL"))?;
            HostAction::Register(input)
        }
        PluginRoute::Install => {
            let input = serde_json::from_slice::<Install>(bytes).map_err(|_| bad_request())?;
            if !valid_plugin_id(&input.id) || !valid_version(&input.version) {
                return Err(bad_request());
            }
            HostAction::Install(input)
        }
        PluginRoute::Activate { id } if valid_plugin_id(id) => {
            let input = serde_json::from_slice::<Activate>(bytes).map_err(|_| bad_request())?;
            if !valid_version(&input.version) {
                return Err(bad_request());
            }
            verify_activation(&state, id, &input.version).await?;
            HostAction::Activate { id, input }
        }
        PluginRoute::Uninstall { id, version } if valid_plugin_id(id) && valid_version(version) => {
            // The host checks the active version under its own lock.
            let require_inactive = !bound_providers(&state, id).await?.is_empty();
            HostAction::Uninstall {
                id,
                version,
                require_inactive,
            }
        }
        PluginRoute::UninstallAll { id } if valid_plugin_id(id) => {
            if let Some(provider) = bound_providers(&state, id).await?.first() {
                return Err(error(
                    StatusCode::CONFLICT,
                    format!(
                        "Unbind plugin {id} from provider {} before uninstalling it",
                        provider.name
                    ),
                ));
            }
            HostAction::UninstallAll { id }
        }
        _ => return Err(bad_request()),
    };

    let reply = action
        .send(request.request_context().query_string())
        .await?;
    let response = match reply.body {
        Some(body) => (reply.status, Json(body)).into_response(),
        None => reply.status.into_response(),
    };
    let (target_type, target_id) = match &action {
        HostAction::Register(input) => ("plugin_repository", input.url.as_str()),
        HostAction::Install(input) => ("provider_plugin", input.id.as_str()),
        HostAction::Activate { id, .. }
        | HostAction::Uninstall { id, .. }
        | HostAction::UninstallAll { id } => ("provider_plugin", *id),
        _ => return Ok(response),
    };
    Ok(super::shared::attach_admin_audit_response(
        response,
        "admin_provider_plugin_changed",
        route.kind(),
        target_type,
        target_id,
    ))
}
