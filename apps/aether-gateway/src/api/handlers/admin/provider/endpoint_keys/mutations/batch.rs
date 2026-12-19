use crate::api::handlers::admin::provider::shared::payloads::AdminProviderKeyBatchDeleteRequest;
use crate::api::handlers::admin::request::{AdminAppState, AdminRequestContext};
use crate::GatewayError;
use axum::{
    body::{Body, Bytes},
    http,
    response::{IntoResponse, Response},
    Json,
};
use std::collections::BTreeSet;

pub(super) async fn maybe_handle(
    state: &AdminAppState<'_>,
    request_context: &AdminRequestContext<'_>,
    request_body: Option<&Bytes>,
) -> Result<Option<Response<Body>>, GatewayError> {
    let Some(decision) = request_context.decision() else {
        return Ok(None);
    };
    if decision.route_family.as_deref() != Some("endpoints_manage")
        || decision.route_kind.as_deref() != Some("batch_delete_keys")
        || request_context.method() != http::Method::POST
        || request_context.path() != "/api/admin/endpoints/keys/batch-delete"
    {
        return Ok(None);
    }

    let Some(request_body) = request_body else {
        return Ok(Some(bad_request_response("请求体不能为空")));
    };
    let payload = match serde_json::from_slice::<AdminProviderKeyBatchDeleteRequest>(request_body) {
        Ok(payload) => payload,
        Err(_) => return Ok(Some(bad_request_response("请求体必须是合法的 JSON 对象"))),
    };
    if payload.ids.len() > 100 {
        return Ok(Some(bad_request_response("ids 最多 100 个")));
    }
    let mut seen = BTreeSet::new();
    let ids = payload
        .ids
        .iter()
        .filter(|id| !id.trim().is_empty() && seen.insert(id.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    let deleted = state.delete_provider_catalog_keys(&ids, None).await?;
    Ok(Some(
        Json(crate::api::handlers::shared::console::deletion_result(
            payload.ids.len(),
            &payload.ids,
            &deleted,
        ))
        .into_response(),
    ))
}

fn bad_request_response(detail: impl Into<String>) -> Response<Body> {
    crate::api::handlers::shared::console::error_response(http::StatusCode::BAD_REQUEST, detail)
}
