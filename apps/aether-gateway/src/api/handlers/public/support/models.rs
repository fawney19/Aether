use axum::{body::Body, response::Response};

pub(super) use super::{query_param_value, AppState, GatewayPublicRequestContext};

mod responses;
mod route;
mod shared;

pub(crate) use self::responses::build_models_auth_error_response;
#[cfg(test)]
pub(crate) use self::shared::filter_eligible_model_rows;
pub(crate) use self::shared::{matches_model_mapping_for_models, models_api_format};

pub(super) async fn maybe_build_local_models_response(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
) -> Option<Response<Body>> {
    route::maybe_build_local_models_route_response(state, request_context).await
}
