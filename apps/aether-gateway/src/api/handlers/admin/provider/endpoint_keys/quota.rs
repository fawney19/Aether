use crate::api::handlers::admin::provider::shared::paths::admin_provider_id_for_refresh_quota;
use crate::api::handlers::admin::provider::shared::payloads::{
    AdminProviderQuotaRefreshRequest, OAUTH_ACCOUNT_BLOCK_PREFIX,
};
use crate::api::handlers::admin::request::{AdminAppState, AdminRequestContext};
use crate::GatewayError;
use aether_admin::console::BatchSummary;
use axum::{
    body::{Body, Bytes},
    http,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use std::collections::BTreeMap;

use super::super::oauth::quota::dispatch::refresh_provider_pool_quota_locally;
use super::super::oauth::quota::shared::normalize_string_id_list;
use super::super::oauth::quota::shared::{
    provider_quota_refresh_endpoint_for_provider, provider_quota_refresh_missing_endpoint_message,
    provider_type_supports_quota_refresh, unsupported_provider_quota_refresh_message,
};
use super::super::write::provider::reconcile_admin_fixed_provider_template_endpoints;

fn empty_quota_response(message: &str, submitted: usize) -> Response<Body> {
    Json(json!({
        "batch": BatchSummary::for_inputs(submitted, 0, 0),
        "success": 0,
        "failed": 0,
        "total": 0,
        "results": [],
        "message": message,
        "auto_removed": 0,
    }))
    .into_response()
}

pub(super) async fn maybe_handle(
    state: &AdminAppState<'_>,
    request_context: &AdminRequestContext<'_>,
    request_body: Option<&Bytes>,
) -> Result<Option<Response<Body>>, GatewayError> {
    let Some(decision) = request_context.decision() else {
        return Ok(None);
    };

    if decision.route_family.as_deref() != Some("endpoints_manage")
        || decision.route_kind.as_deref() != Some("refresh_quota")
        || request_context.method() != http::Method::POST
        || !request_context
            .path()
            .starts_with("/api/admin/endpoints/providers/")
        || !request_context.path().ends_with("/refresh-quota")
    {
        return Ok(None);
    }

    let Some(provider_id) = admin_provider_id_for_refresh_quota(request_context.path()) else {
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

    let normalized_provider_type = provider.provider_type.trim().to_ascii_lowercase();

    let payload = if let Some(request_body) = request_body.filter(|body| !body.is_empty()) {
        match serde_json::from_slice::<AdminProviderQuotaRefreshRequest>(request_body) {
            Ok(payload) => payload,
            Err(_) => {
                return Ok(Some(
                    (
                        http::StatusCode::BAD_REQUEST,
                        Json(json!({ "detail": "请求体必须是合法的 JSON 对象" })),
                    )
                        .into_response(),
                ));
            }
        }
    } else {
        AdminProviderQuotaRefreshRequest { key_ids: None }
    };

    let submitted = payload.key_ids.as_ref().map(Vec::len);
    let is_fixed_provider = state
        .fixed_provider_template(&provider.provider_type)
        .is_some();
    if !is_fixed_provider && !provider_type_supports_quota_refresh(&normalized_provider_type) {
        return Ok(None);
    }

    let mut endpoints = state
        .list_provider_catalog_endpoints_by_provider_ids(std::slice::from_ref(&provider_id))
        .await?;
    let mut endpoint =
        provider_quota_refresh_endpoint_for_provider(&normalized_provider_type, &endpoints, true);

    if endpoint.is_none() && is_fixed_provider {
        if !state.has_provider_catalog_data_writer() {
            if !provider_type_supports_quota_refresh(&normalized_provider_type) {
                return Ok(Some(empty_quota_response(
                    &unsupported_provider_quota_refresh_message(&normalized_provider_type),
                    submitted.unwrap_or_default(),
                )));
            }
            return Ok(Some(
                (
                    http::StatusCode::BAD_REQUEST,
                    Json(json!({ "detail": "固定 Provider 端点缺失，且 provider catalog writer 不可用，无法自动补全端点" })),
                )
                    .into_response(),
            ));
        }
        reconcile_admin_fixed_provider_template_endpoints(state, &provider).await?;
        endpoints = state
            .list_provider_catalog_endpoints_by_provider_ids(std::slice::from_ref(&provider_id))
            .await?;
        endpoint = provider_quota_refresh_endpoint_for_provider(
            &normalized_provider_type,
            &endpoints,
            true,
        );
    }

    if !provider_type_supports_quota_refresh(&normalized_provider_type) {
        return Ok(Some(empty_quota_response(
            &unsupported_provider_quota_refresh_message(&normalized_provider_type),
            submitted.unwrap_or_default(),
        )));
    }

    let Some(endpoint) = endpoint else {
        let detail = provider_quota_refresh_missing_endpoint_message(&normalized_provider_type);
        return Ok(Some(
            (
                http::StatusCode::BAD_REQUEST,
                Json(json!({ "detail": detail })),
            )
                .into_response(),
        ));
    };

    // Keep fixed-provider endpoint reconciliation, including for providers
    // without quota support. An explicit empty selection never scans keys.
    let selected_key_ids = normalize_string_id_list(payload.key_ids);
    if let (Some(count), None) = (submitted, &selected_key_ids) {
        return Ok(Some(empty_quota_response("未提供可刷新的 Key", count)));
    }

    let keys = if let Some(ids) = selected_key_ids {
        let mut by_id = state
            .read_provider_catalog_keys_by_ids(&ids)
            .await?
            .into_iter()
            .filter(|key| key.provider_id == provider_id)
            .map(|key| (key.id.clone(), key))
            .collect::<BTreeMap<_, _>>();
        ids.iter()
            .filter_map(|id| by_id.remove(id))
            .collect::<Vec<_>>()
    } else {
        state
            .list_provider_catalog_keys_by_provider_ids(std::slice::from_ref(&provider_id))
            .await?
            .into_iter()
            .filter(|key| {
                key.is_active
                    || key
                        .oauth_invalid_reason
                        .as_deref()
                        .map(str::trim)
                        .is_some_and(|value| value.starts_with(OAUTH_ACCOUNT_BLOCK_PREFIX))
            })
            .collect()
    };

    if keys.is_empty() {
        let message = if submitted.is_some() {
            "未提供可刷新的 Key"
        } else {
            "没有可刷新的 Key"
        };
        return Ok(Some(empty_quota_response(
            message,
            submitted.unwrap_or_default(),
        )));
    }

    let input_count = submitted.unwrap_or(keys.len());
    let Some(mut payload) = refresh_provider_pool_quota_locally(
        state,
        &provider,
        &endpoint,
        &normalized_provider_type,
        keys,
        None,
    )
    .await?
    else {
        return Ok(None);
    };
    if let (Some(success), Some(failed)) = (payload["success"].as_u64(), payload["failed"].as_u64())
    {
        payload["batch"] = json!(BatchSummary::for_inputs(
            input_count,
            success as usize,
            failed as usize
        ));
    }
    Ok(Some(Json(payload).into_response()))
}
