use super::admin_gemini_files_error_response;
use crate::api::handlers::admin::request::{AdminAppState, AdminRequestContext};
use crate::api::handlers::admin::shared::is_admin_gemini_files_upload_root;
use crate::GatewayError;
use axum::body::{Body, Bytes};
use axum::http::{self, Response};
use axum::response::IntoResponse;
use axum::Json;

mod request;
mod stage;
mod support;

pub(super) async fn maybe_build_local_admin_gemini_files_upload_response(
    state: &AdminAppState<'_>,
    request_context: &AdminRequestContext<'_>,
    request_body: Option<&Bytes>,
) -> Result<Option<Response<Body>>, GatewayError> {
    match request_context
        .decision()
        .and_then(|decision| decision.route_kind.as_deref())
    {
        Some("upload")
            if request_context.method() == http::Method::POST
                && is_admin_gemini_files_upload_root(request_context.path()) =>
        {
            // Reject missing targets before parsing and encoding a large upload.
            let (submitted, key_ids) = match support::upload_targets(state, request_context) {
                Ok(targets) => targets,
                Err((status, message)) => {
                    return Ok(Some(admin_gemini_files_error_response(status, message)))
                }
            };
            let upload = match request::admin_gemini_files_parse_upload_request(
                state,
                request_context,
                request_body,
            ) {
                Ok(upload) => upload,
                Err(detail) => {
                    return Ok(Some(admin_gemini_files_error_response(
                        http::StatusCode::BAD_REQUEST,
                        detail,
                    )));
                }
            };
            let response = stage::admin_gemini_files_upload_across_keys(
                state,
                submitted,
                request_context.trace_id(),
                &upload,
                &key_ids,
            )
            .await?;
            Ok(Some(Json(response).into_response()))
        }
        _ => Ok(None),
    }
}
