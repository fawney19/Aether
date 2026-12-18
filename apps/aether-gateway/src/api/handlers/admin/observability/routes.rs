use super::{monitoring, overview, stats, usage};
use crate::api::handlers::admin::request::{AdminRouteRequest, AdminRouteResult};

pub(crate) async fn maybe_build_local_admin_observability_response(
    request: AdminRouteRequest<'_>,
) -> AdminRouteResult {
    let context = request.request_context();
    if context.route_family() == Some("reporting_settings")
        && context.method() == axum::http::Method::PUT
    {
        use crate::api::handlers::shared::insights;
        let response = match context.route_kind() {
            Some("monthly_budget") => {
                insights::update_budget(
                    request.state().app(),
                    aether_analytics::Scope::Installation,
                    request.request_body(),
                )
                .await
            }
            Some("key_assignment") => {
                insights::assign_key(request.state().app(), request.request_body()).await
            }
            _ => return Ok(None),
        };
        return Ok(Some(response));
    }
    if let Some(response) =
        overview::maybe_build_overview_response(&request.state(), &request.request_context())
            .await?
    {
        return Ok(Some(response));
    }
    if let Some(response) =
        stats::maybe_build_local_admin_stats_response(&request.state(), &request.request_context())
            .await?
    {
        return Ok(Some(response));
    }

    if let Some(response) = monitoring::maybe_build_local_admin_monitoring_response(
        &request.state(),
        &request.request_context(),
    )
    .await?
    {
        return Ok(Some(response));
    }

    if let Some(response) = usage::maybe_build_local_admin_usage_response(
        &request.state(),
        &request.request_context(),
        request.request_body(),
    )
    .await?
    {
        return Ok(Some(response));
    }

    Ok(None)
}
