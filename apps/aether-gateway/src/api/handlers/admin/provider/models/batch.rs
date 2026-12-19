use super::payloads::build_admin_provider_model_response;
use crate::api::handlers::admin::provider::shared::paths::admin_provider_models_batch_path;
use crate::api::handlers::admin::provider::shared::payloads::AdminProviderModelCreateRequest;
use crate::api::handlers::admin::request::{AdminAppState, AdminRequestContext};
use crate::api::handlers::admin::shared::attach_admin_audit_response;
use crate::api::handlers::shared::console;
use crate::GatewayError;
use aether_data_contracts::repository::global_models::ProviderModelsCreation;
use axum::{
    body::{Body, Bytes},
    http,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_ADMIN_PROVIDER_MODEL_BATCH_ITEMS: usize = 100;

fn validate_admin_provider_model_batch(
    payloads: Vec<AdminProviderModelCreateRequest>,
) -> Result<Vec<(String, AdminProviderModelCreateRequest)>, String> {
    if payloads.len() > MAX_ADMIN_PROVIDER_MODEL_BATCH_ITEMS {
        return Err(format!(
            "批量创建模型最多支持 {MAX_ADMIN_PROVIDER_MODEL_BATCH_ITEMS} 条"
        ));
    }

    let mut normalized = Vec::with_capacity(payloads.len());
    let mut seen = BTreeSet::new();
    for mut payload in payloads {
        let normalized_name = payload.provider_model_name.trim().to_string();
        if normalized_name.is_empty() {
            return Err("provider_model_name 不能为空".to_string());
        }
        if !seen.insert(normalized_name.clone()) {
            return Err(format!("批量请求中包含重复模型 {normalized_name}"));
        }
        payload.provider_model_name = normalized_name.clone();
        normalized.push((normalized_name, payload));
    }
    Ok(normalized)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Mapping {
    provider_id: String,
    model_id: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteMappings {
    items: Vec<Mapping>,
}

async fn delete_mappings(
    state: &AdminAppState<'_>,
    body: Option<&Bytes>,
) -> Result<Response<Body>, GatewayError> {
    let bad = |detail| console::error_response(http::StatusCode::BAD_REQUEST, detail);
    let Some(request) = body.and_then(|bytes| serde_json::from_slice::<DeleteMappings>(bytes).ok())
    else {
        return Ok(bad("请提供待移除的模型关联列表 items"));
    };
    let submitted = request.items.len();
    if !(1..=MAX_ADMIN_PROVIDER_MODEL_BATCH_ITEMS).contains(&submitted) {
        return Ok(bad("每次批量移除需提供 1 至 100 条模型关联"));
    }
    let mut owners = std::collections::BTreeMap::new();
    let mut ids = Vec::with_capacity(submitted);
    for item in request.items {
        let id = item.model_id.trim();
        let provider = item.provider_id.trim();
        if id.is_empty() || provider.is_empty() {
            return Ok(bad("模型关联 ID 和提供商 ID 不能为空"));
        }
        match owners.insert(id.to_owned(), provider.to_owned()) {
            None => ids.push(id.to_owned()),
            Some(owner) if owner != provider => return Ok(bad("同一关联不能指定不同的提供商")),
            _ => {}
        }
    }
    if !state.has_global_model_data_writer() {
        return Ok(console::error_response(
            http::StatusCode::SERVICE_UNAVAILABLE,
            "模型写入暂不可用",
        ));
    }
    let deleted = state
        .delete_admin_provider_models(&owners)
        .await?
        .into_iter()
        .collect::<BTreeSet<_>>();
    Ok(attach_admin_audit_response(
        Json(console::deletion_result(submitted, &ids, &deleted)).into_response(),
        "admin_provider_models_batch_deleted",
        "batch_delete_provider_models",
        "provider_models_batch",
        "batch",
    ))
}

pub(super) async fn maybe_handle(
    state: &AdminAppState<'_>,
    request_context: &AdminRequestContext<'_>,
    request_body: Option<&Bytes>,
) -> Result<Option<Response<Body>>, GatewayError> {
    if request_context.route_family() == Some("provider_models_manage")
        && request_context.route_kind() == Some("batch_delete_provider_models")
        && request_context.method() == http::Method::POST
        && request_context.path() == "/api/admin/provider-models/batch-delete"
    {
        return delete_mappings(state, request_body).await.map(Some);
    }
    if request_context.route_family() == Some("provider_models_manage")
        && request_context.route_kind() == Some("batch_create_provider_models")
        && request_context.method() == http::Method::POST
        && request_context.path().ends_with("/models/batch")
    {
        let Some(provider_id) = admin_provider_models_batch_path(request_context.path()) else {
            return Ok(Some(
                (
                    http::StatusCode::NOT_FOUND,
                    Json(json!({ "detail": "Provider 不存在" })),
                )
                    .into_response(),
            ));
        };
        let Some(provider) = state
            .read_provider_catalog_providers_by_ids(std::slice::from_ref(&provider_id))
            .await?
            .into_iter()
            .next()
        else {
            return Ok(Some(
                (
                    http::StatusCode::NOT_FOUND,
                    Json(json!({ "detail": format!("Provider {provider_id} 不存在") })),
                )
                    .into_response(),
            ));
        };
        let Some(request_body) = request_body else {
            return Ok(Some(
                (
                    http::StatusCode::BAD_REQUEST,
                    Json(json!({ "detail": "请求体不能为空" })),
                )
                    .into_response(),
            ));
        };
        let payloads =
            match serde_json::from_slice::<Vec<AdminProviderModelCreateRequest>>(request_body) {
                Ok(payloads) => payloads,
                Err(_) => {
                    return Ok(Some(
                        (
                            http::StatusCode::BAD_REQUEST,
                            Json(json!({ "detail": "请求体必须是合法的 JSON 数组" })),
                        )
                            .into_response(),
                    ));
                }
            };
        let payloads = match validate_admin_provider_model_batch(payloads) {
            Ok(payloads) => payloads,
            Err(detail) => {
                return Ok(Some(
                    (
                        http::StatusCode::BAD_REQUEST,
                        Json(json!({ "detail": detail })),
                    )
                        .into_response(),
                ));
            }
        };

        // Complete request validation before the first write so a bad later item cannot leave
        // an earlier subset committed while the endpoint returns a validation error.
        let names = payloads
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        let existing = state
            .provider_model_ids_by_name(&provider_id, &names)
            .await?;
        let mut staged = Vec::new();
        for (normalized_name, payload) in payloads {
            if existing.contains_key(&normalized_name) {
                continue;
            }
            let record = match state
                .build_admin_provider_model_create_record(&provider_id, payload, Some(&existing))
                .await
            {
                Ok(record) => record,
                Err(detail) => {
                    return Ok(Some(
                        (
                            http::StatusCode::BAD_REQUEST,
                            Json(json!({ "detail": detail })),
                        )
                            .into_response(),
                    ));
                }
            };
            staged.push(record);
        }

        let created = match state.create_admin_provider_models(&staged).await? {
            ProviderModelsCreation::Created(created) => created,
            ProviderModelsCreation::UnknownGlobalModel(id) => {
                return Ok(Some(console::error_response(
                    http::StatusCode::BAD_REQUEST,
                    format!("GlobalModel {id} 不存在"),
                )));
            }
        };
        let now_unix_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        return Ok(Some(
            Json(serde_json::Value::Array(
                created
                    .iter()
                    .map(|model| {
                        build_admin_provider_model_response(&provider, model, now_unix_secs)
                    })
                    .collect(),
            ))
            .into_response(),
        ));
    }

    Ok(None)
}

#[cfg(test)]
mod tests;
