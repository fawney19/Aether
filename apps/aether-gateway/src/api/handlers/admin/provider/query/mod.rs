use crate::api::handlers::admin::request::{AdminAppState, AdminRequestContext};
use crate::GatewayError;
use axum::body::{Body, Bytes};
use axum::http::Response;

pub(crate) mod models;
pub(crate) mod payload;
pub(crate) mod response;
mod routes;

pub(crate) async fn maybe_build_local_admin_provider_query_response(
    state: &AdminAppState<'_>,
    request_context: &AdminRequestContext<'_>,
    request_body: Option<&Bytes>,
) -> Result<Option<Response<Body>>, GatewayError> {
    routes::maybe_build_local_admin_provider_query_response(state, request_context, request_body)
        .await
}
