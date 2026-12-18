use crate::api::handlers::admin::provider::shared::paths::admin_update_key_id;
use crate::api::handlers::admin::provider::shared::payloads::AdminProviderKeyUpdatePatch;
use crate::api::handlers::admin::provider::write::keys::{
    admin_provider_key_update_requires_immediate_model_fetch,
    build_provider_catalog_key_admin_cas_update,
};
use crate::api::handlers::admin::request::{AdminAppState, AdminRequestContext};
use crate::background::maintenance::ensure_provider_key_pool_scores_for_keys;
use crate::providers::model_fetch::perform_model_fetch_for_key;
use crate::providers::provider_key_auth::provider_key_effective_api_formats;
use crate::GatewayError;
use aether_scheduling_runtime::provider_pool_config;
use axum::{
    body::{Body, Bytes},
    http,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) async fn maybe_handle(
    state: &AdminAppState<'_>,
    request_context: &AdminRequestContext<'_>,
    request_body: Option<&Bytes>,
) -> Result<Option<Response<Body>>, GatewayError> {
    let Some(decision) = request_context.decision() else {
        return Ok(None);
    };
    if decision.route_family.as_deref() != Some("endpoints_manage")
        || decision.route_kind.as_deref() != Some("update_key")
        || request_context.method() != http::Method::PUT
        || !request_context
            .path()
            .starts_with("/api/admin/endpoints/keys/")
    {
        return Ok(None);
    }

    let Some(key_id) = admin_update_key_id(request_context.path()) else {
        return Ok(Some(not_found_response("Key 不存在")));
    };
    let Some(request_body) = request_body else {
        return Ok(Some(bad_request_response("请求体不能为空")));
    };
    if !state.has_provider_catalog_data_reader() {
        return Ok(None);
    }

    let raw_value = match serde_json::from_slice::<serde_json::Value>(request_body) {
        Ok(value) => value,
        Err(_) => return Ok(Some(bad_request_response("请求体必须是合法的 JSON 对象"))),
    };
    let Some(raw_payload) = raw_value.as_object().cloned() else {
        return Ok(Some(bad_request_response("请求体必须是合法的 JSON 对象")));
    };
    let patch = match AdminProviderKeyUpdatePatch::from_object(raw_payload) {
        Ok(patch) => patch,
        Err(_) => return Ok(Some(bad_request_response("请求体必须是合法的 JSON 对象"))),
    };

    let Some(existing_key) = state
        .read_provider_catalog_keys_by_ids(std::slice::from_ref(&key_id))
        .await?
        .into_iter()
        .next()
    else {
        return Ok(Some(not_found_response(format!("Key {key_id} 不存在"))));
    };
    let Some(provider) = state
        .read_provider_catalog_providers_by_ids(std::slice::from_ref(&existing_key.provider_id))
        .await?
        .into_iter()
        .next()
    else {
        return Ok(Some(not_found_response(format!(
            "Provider {} 不存在",
            existing_key.provider_id
        ))));
    };

    let updated_record = match state
        .build_admin_update_provider_key_record(&provider, &existing_key, patch)
        .await
    {
        Ok(record) => record,
        Err(detail) => return Ok(Some(bad_request_response(detail))),
    };
    let admin_update = build_provider_catalog_key_admin_cas_update(
        &existing_key,
        updated_record.clone(),
        &provider.provider_type,
    );
    let saved = match crate::api::handlers::admin::provider_plugins::guard_key_write(
        state,
        &provider,
        std::slice::from_ref(&updated_record),
        state.compare_and_update_provider_catalog_key_admin_state(&admin_update),
    )
    .await
    {
        Ok(result) => result?,
        Err(err) => return Ok(Some(err.into_response())),
    };
    if !saved {
        return Ok(Some(conflict_response(
            "Key 凭据或配置已被其他请求更新，请刷新后重试",
        )));
    }
    let Some(mut updated) = state
        .read_provider_catalog_keys_by_ids(std::slice::from_ref(&key_id))
        .await?
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    if updated_record.learned_rpm_limit != existing_key.learned_rpm_limit {
        let Some(reloaded) = state
            .set_provider_catalog_key_learned_rpm_limit(
                &key_id,
                updated_record.learned_rpm_limit,
                updated_record.updated_at_unix_secs,
            )
            .await?
        else {
            return Ok(None);
        };
        updated = reloaded;
    }
    let should_overwrite_allowed_models_immediately =
        admin_provider_key_update_requires_immediate_model_fetch(&existing_key, &updated);
    let updated = if should_overwrite_allowed_models_immediately {
        let summary =
            perform_model_fetch_for_key(state.as_ref(), &provider.id, &updated.id).await?;
        if summary.succeeded == 0 {
            let detail = state
                .read_provider_catalog_keys_by_ids(std::slice::from_ref(&key_id))
                .await?
                .into_iter()
                .next()
                .and_then(|key| key.last_models_fetch_error)
                .unwrap_or_else(|| "未获取到可用上游模型".to_string());
            return Err(GatewayError::Internal(format!(
                "开启自动获取模型后同步上游模型失败: {detail}"
            )));
        }

        state
            .read_provider_catalog_keys_by_ids(std::slice::from_ref(&key_id))
            .await?
            .into_iter()
            .next()
            .unwrap_or(updated)
    } else {
        updated
    };
    let now_unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let endpoints = state
        .list_provider_catalog_endpoints_by_provider_ids(std::slice::from_ref(&provider.id))
        .await?;
    if let Some(pool_config) = provider_pool_config(&provider) {
        let score_ensure_budget = (pool_config.score_fallback_scan_limit as usize).clamp(1, 50_000);
        if let Err(err) = ensure_provider_key_pool_scores_for_keys(
            state.as_ref(),
            &provider,
            &pool_config,
            &endpoints,
            std::slice::from_ref(&updated),
            now_unix_secs,
            score_ensure_budget,
        )
        .await
        {
            tracing::debug!(
                provider_id = %provider.id,
                key_id = %updated.id,
                error = ?err,
                "gateway admin provider key update: failed to seed pool score rows"
            );
        }
    }
    let api_formats =
        provider_key_effective_api_formats(&updated, &provider.provider_type, &endpoints);

    Ok(Some(
        Json(state.build_admin_provider_key_response(
            &updated,
            &provider.provider_type,
            &api_formats,
            now_unix_secs,
        ))
        .into_response(),
    ))
}

fn bad_request_response(detail: impl Into<String>) -> Response<Body> {
    (
        http::StatusCode::BAD_REQUEST,
        Json(json!({ "detail": detail.into() })),
    )
        .into_response()
}

fn not_found_response(detail: impl Into<String>) -> Response<Body> {
    (
        http::StatusCode::NOT_FOUND,
        Json(json!({ "detail": detail.into() })),
    )
        .into_response()
}

fn conflict_response(detail: impl Into<String>) -> Response<Body> {
    (
        http::StatusCode::CONFLICT,
        Json(json!({ "detail": detail.into() })),
    )
        .into_response()
}
