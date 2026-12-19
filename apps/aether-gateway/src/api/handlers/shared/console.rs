//! Response conventions for the console. Do not apply these to inference,
//! webhooks, file transfers, or streaming responses.
use axum::{
    body::{to_bytes, Body},
    http::{header, Response, StatusCode},
    response::IntoResponse,
    Json,
};
use http_body::Body as _;
use serde_json::{json, Value};

use crate::GatewayError;

const MAX_ERROR_BYTES: usize = 32 * 1024;

pub(crate) use aether_admin::console::Pagination;

/// Preserve the order of failed inputs. Never return metadata for IDs
/// belonging to a different provider.
pub(crate) fn deletion_result(
    submitted: usize,
    ids: &[String],
    deleted: &std::collections::BTreeSet<String>,
) -> Value {
    let failed = ids
        .iter()
        .filter(|id| !deleted.contains(*id))
        .map(|id| json!({ "id": id, "error": "not found" }))
        .collect::<Vec<_>>();
    let mut result = json!({
        "batch": aether_admin::console::BatchSummary::for_inputs(submitted, deleted.len(), failed.len()),
        "success_count": deleted.len(),
        "failed_count": failed.len(),
    });
    result["failed"] = Value::Array(failed);
    result
}

fn error_type(status: StatusCode) -> &'static str {
    match status {
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY => "invalid_request",
        StatusCode::UNAUTHORIZED => "authentication_required",
        StatusCode::FORBIDDEN => "permission_denied",
        StatusCode::NOT_FOUND => "not_found",
        StatusCode::METHOD_NOT_ALLOWED => "method_not_allowed",
        StatusCode::CONFLICT => "conflict",
        StatusCode::GONE => "gone",
        StatusCode::PAYLOAD_TOO_LARGE => "payload_too_large",
        StatusCode::UNSUPPORTED_MEDIA_TYPE => "unsupported_media_type",
        StatusCode::PRECONDITION_REQUIRED => "precondition_required",
        StatusCode::TOO_MANY_REQUESTS => "rate_limit_error",
        StatusCode::NOT_IMPLEMENTED => "not_implemented",
        StatusCode::BAD_GATEWAY => "bad_gateway",
        StatusCode::SERVICE_UNAVAILABLE => "service_unavailable",
        StatusCode::GATEWAY_TIMEOUT => "gateway_timeout",
        _ if status.is_server_error() => "internal_error",
        _ => "http_error",
    }
}

// Written once by typed handlers. Older callers still read the top-level detail.
#[derive(Clone)]
struct FormattedError;

pub(crate) fn error_response(status: StatusCode, message: impl Into<String>) -> Response<Body> {
    json_response(status, json!({ "detail": message.into() }))
}

/// Complete the original object in place before Axum serializes it.
pub(crate) fn json_response(status: StatusCode, mut payload: Value) -> Response<Body> {
    if !status.is_client_error() && !status.is_server_error() {
        return (status, Json(payload)).into_response();
    }
    complete_error(status, &mut payload);
    let mut response = (status, Json(payload)).into_response();
    response.extensions_mut().insert(FormattedError);
    response
}

// Preserve validation arrays, conflict data, typed errors, and explicit fields.
// Never display arbitrary payloads or the raw request in a synthesized message.
fn complete_error(status: StatusCode, body: &mut Value) -> bool {
    let Some(payload) = body.as_object_mut() else {
        return false;
    };
    let message = payload
        .get("error")
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
        .or_else(|| payload.get("detail").and_then(Value::as_str))
        .or_else(|| payload.get("detail")?.get("message")?.as_str())
        .or_else(|| payload.get("message").and_then(Value::as_str))
        .unwrap_or_else(|| status.canonical_reason().unwrap_or("Request failed"))
        .to_owned();
    let Some(error) = payload
        .entry("error")
        .or_insert_with(|| json!({}))
        .as_object_mut()
    else {
        return false;
    };
    let mut changed = false;
    if !error.contains_key("type") {
        error.insert("type".into(), json!(error_type(status)));
        changed = true;
    }
    if !error.contains_key("message") {
        error.insert("message".into(), json!(message));
        changed = true;
    }
    if !payload.contains_key("detail") {
        payload.insert("detail".into(), Value::String(message));
        changed = true;
    }
    changed
}

/// Only legacy, fixed-size JSON failures need adaptation. Check the actual body
/// hint before the admission layer wraps it in a stream. Never trust a length
/// supplied by an upstream. Successful responses are not decoded or copied.
pub(crate) async fn normalize_error(
    response: Response<Body>,
) -> Result<Response<Body>, GatewayError> {
    let status = response.status();
    if !(status.is_client_error() || status.is_server_error())
        || response.extensions().get::<FormattedError>().is_some()
        || response.headers().contains_key(header::CONTENT_ENCODING)
        || response.headers().contains_key(header::CONTENT_DISPOSITION)
        || !response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(';').next())
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"))
        || !matches!(response.body().size_hint().exact(), Some(len) if len > 0 && len <= MAX_ERROR_BYTES as u64)
    {
        return Ok(response);
    }
    let (mut parts, body) = response.into_parts();
    let bytes = to_bytes(body, MAX_ERROR_BYTES)
        .await
        .map_err(|_| GatewayError::Internal("failed to read console error response".into()))?;
    let mut value = match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) => value,
        Err(_) => return Ok(Response::from_parts(parts, Body::from(bytes))),
    };
    if !complete_error(status, &mut value) {
        return Ok(Response::from_parts(parts, Body::from(bytes)));
    }
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::ETAG);
    Ok(Response::from_parts(
        parts,
        Json(value).into_response().into_body(),
    ))
}

#[cfg(test)]
mod tests;
