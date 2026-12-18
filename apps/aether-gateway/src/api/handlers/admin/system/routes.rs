use super::{adaptive, proxy_nodes, settings};
use crate::api::handlers::admin::provider::pool_admin;
use crate::api::handlers::admin::request::{AdminRouteRequest, AdminRouteResult};

pub(crate) async fn maybe_build_local_admin_system_response(
    request: AdminRouteRequest<'_>,
) -> AdminRouteResult {
    if let Some(response) = settings::maybe_build_local_admin_settings_response(
        &request.state(),
        &request.request_context(),
        request.request_body(),
    )
    .await?
    {
        return Ok(Some(response));
    }

    if let Some(response) = adaptive::maybe_build_local_admin_adaptive_response(
        &request.state(),
        &request.request_context(),
        request.request_body(),
    )
    .await?
    {
        return Ok(Some(response));
    }

    if let Some(response) = pool_admin::maybe_build_local_admin_pool_response(
        &request.state(),
        &request.request_context(),
        request.request_body(),
    )
    .await?
    {
        return Ok(Some(response));
    }

    if let Some(response) = proxy_nodes::maybe_build_local_admin_proxy_nodes_response(
        &request.state(),
        &request.request_context(),
        request.request_headers(),
        request.remote_addr(),
        request.request_body(),
    )
    .await?
    {
        return Ok(Some(response));
    }

    Ok(None)
}
