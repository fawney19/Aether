use super::super::actions::admin_provider_ops_local_action_response;
use super::super::balance_cache::{
    admin_provider_ops_batch_balance_concurrency, configured_provider_balance, read_balance_batch,
    BalanceRefresh,
};
use super::super::config::admin_provider_ops_config_object;
use crate::api::handlers::admin::request::AdminAppState;
use crate::api::handlers::shared::{query_param_optional_bool, query_param_value};
use crate::GatewayError;
use axum::{
    body::{Body, Bytes},
    http,
    response::{IntoResponse, Response},
    Json,
};
use futures_util::stream::{self, StreamExt};
use serde_json::json;
use std::collections::{HashMap, HashSet};

pub(super) async fn handle_admin_provider_ops_batch_balance(
    state: &AdminAppState<'_>,
    query: Option<&str>,
    request_body: Option<&Bytes>,
) -> Result<Response<Body>, GatewayError> {
    let refresh = match query_param_optional_bool(query, "refresh_cached") {
        Some(false) => BalanceRefresh::OnMiss,
        None if query_param_value(query, "refresh_cached").is_some() => {
            return Ok((
                http::StatusCode::BAD_REQUEST,
                Json(json!({ "detail": "refresh_cached 必须为布尔值" })),
            )
                .into_response());
        }
        _ => BalanceRefresh::Background,
    };
    let requested_provider_ids = match request_body {
        Some(body) if !body.is_empty() => match parse_provider_ids(body) {
            Ok(provider_ids) => Some(provider_ids),
            Err(response) => return Ok(response),
        },
        _ => None,
    };

    // A request without ids selects all configured active providers. Reuse
    // those records instead of loading them a second time by id.
    let targets = if let Some(provider_ids) = requested_provider_ids {
        if provider_ids.is_empty() {
            return Ok(Json(json!({})).into_response());
        }
        let mut providers = state
            .read_provider_catalog_providers_by_ids(&provider_ids)
            .await?
            .into_iter()
            .map(|provider| (provider.id.clone(), provider))
            .collect::<HashMap<_, _>>();
        provider_ids
            .into_iter()
            .map(|id| {
                let provider = providers.remove(&id);
                (id, provider)
            })
            .collect::<Vec<_>>()
    } else {
        state
            .list_provider_catalog_providers(true)
            .await?
            .into_iter()
            .filter(|provider| {
                provider
                    .config
                    .as_ref()
                    .and_then(serde_json::Value::as_object)
                    .is_some_and(|config| config.contains_key("provider_ops"))
            })
            .map(|provider| (provider.id.clone(), Some(provider)))
            .collect()
    };

    let configured_ids = targets
        .iter()
        .filter(|(_, provider)| {
            provider
                .as_ref()
                .and_then(admin_provider_ops_config_object)
                .is_some()
        })
        .map(|(id, _)| id.as_str())
        .collect::<Vec<_>>();
    let mut cached = read_balance_batch(state, &configured_ids).await;
    let results = stream::iter(targets.into_iter().map(|(id, provider)| {
        let entry = cached.remove(&id);
        async move {
            let result = match provider.as_ref() {
                Some(p) if admin_provider_ops_config_object(p).is_some() => {
                    configured_provider_balance(state, p, refresh, entry).await
                }
                _ => {
                    admin_provider_ops_local_action_response(
                        state,
                        &id,
                        provider.as_ref(),
                        "query_balance",
                        None,
                    )
                    .await
                }
            };
            (id, result)
        }
    }))
    .buffer_unordered(admin_provider_ops_batch_balance_concurrency())
    .collect::<Vec<_>>()
    .await;

    let payload = results.into_iter().collect::<serde_json::Map<_, _>>();

    Ok(Json(serde_json::Value::Object(payload)).into_response())
}

fn parse_provider_ids(body: &Bytes) -> Result<Vec<String>, Response<Body>> {
    let raw_value = serde_json::from_slice::<serde_json::Value>(body).map_err(|_| {
        (
            http::StatusCode::BAD_REQUEST,
            Json(json!({ "detail": "请求体必须是 provider_id 数组" })),
        )
            .into_response()
    })?;

    let items = raw_value
        .as_array()
        .or_else(|| {
            raw_value
                .get("provider_ids")
                .and_then(serde_json::Value::as_array)
        })
        .ok_or_else(|| {
            (
                http::StatusCode::BAD_REQUEST,
                Json(json!({ "detail": "请求体必须是 provider_id 数组" })),
            )
                .into_response()
        })?;
    let mut seen = HashSet::with_capacity(items.len());
    let mut provider_ids = Vec::with_capacity(items.len());
    for item in items {
        let Some(provider_id) = item.as_str().map(str::trim) else {
            return Err((
                http::StatusCode::BAD_REQUEST,
                Json(json!({ "detail": "provider_ids 必须是非空字符串数组" })),
            )
                .into_response());
        };
        if provider_id.is_empty() {
            return Err((
                http::StatusCode::BAD_REQUEST,
                Json(json!({ "detail": "provider_ids 必须是非空字符串数组" })),
            )
                .into_response());
        }
        if seen.insert(provider_id) {
            provider_ids.push(provider_id.to_string());
        }
    }
    Ok(provider_ids)
}

#[cfg(test)]
mod tests;
