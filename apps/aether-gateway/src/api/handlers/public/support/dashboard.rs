pub(super) use super::{
    build_auth_error_response, build_unhandled_public_support_response, query_param_value,
    resolve_authenticated_local_user, AppState, GatewayError, GatewayPublicRequestContext,
};
use axum::{body::Body, http, response::Response};

mod filters;

use self::filters::{
    decision_route_kind, handle_dashboard_daily_stats_get, handle_dashboard_provider_status_get,
    handle_dashboard_recent_requests_get, handle_dashboard_stats_get,
};

pub(super) async fn maybe_build_local_dashboard_response(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    headers: &http::HeaderMap,
) -> Response<Body> {
    match decision_route_kind(request_context) {
        Some("stats")
            if request_context.request_method == http::Method::GET
                && request_context.request_path == "/api/dashboard/stats" =>
        {
            handle_dashboard_stats_get(state, request_context, headers).await
        }
        Some("recent_requests")
            if request_context.request_method == http::Method::GET
                && request_context.request_path == "/api/dashboard/recent-requests" =>
        {
            handle_dashboard_recent_requests_get(state, request_context, headers).await
        }
        Some("provider_status")
            if request_context.request_method == http::Method::GET
                && request_context.request_path == "/api/dashboard/provider-status" =>
        {
            handle_dashboard_provider_status_get(state, request_context, headers).await
        }
        Some("daily_stats")
            if request_context.request_method == http::Method::GET
                && request_context.request_path == "/api/dashboard/daily-stats" =>
        {
            handle_dashboard_daily_stats_get(state, request_context, headers).await
        }
        _ => build_unhandled_public_support_response(request_context),
    }
}

#[cfg(test)]
mod tests;
