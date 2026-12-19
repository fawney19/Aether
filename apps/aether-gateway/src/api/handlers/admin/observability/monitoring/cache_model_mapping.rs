use super::cache_config::ADMIN_MONITORING_REDIS_CACHE_CATEGORIES;
use super::cache_store::list_cache_inventory_keys;
use crate::api::handlers::admin::request::{AdminAppState, AdminRequestContext};
use crate::api::handlers::admin::shared::query_param_value;
use crate::GatewayError;
use axum::{
    body::Body,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};

const MAPPING_PREFIXES: &[&str] = &[
    "model:id:",
    "model:provider_global:",
    "global_model:id:",
    "global_model:name:",
    "global_model:resolve:",
];

// The inventory is sorted by logical key. Locate both ends of the contiguous
// prefix range without iterating over every key again for each category.
fn count_prefix(keys: &[String], prefix: &str) -> usize {
    let start = keys.partition_point(|key| key.as_str() < prefix);
    keys[start..].partition_point(|key| key.starts_with(prefix))
}

fn model_mapping_stats(backend: &str, keys: &[String]) -> Value {
    let provider_global = count_prefix(keys, "model:provider_global:")
        - count_prefix(keys, "model:provider_global:hits:");
    let breakdown = std::collections::BTreeMap::from([
        ("model_by_id", count_prefix(keys, "model:id:")),
        ("model_by_provider_global", provider_global),
        ("global_model_by_id", count_prefix(keys, "global_model:id:")),
        (
            "global_model_by_name",
            count_prefix(keys, "global_model:name:"),
        ),
        (
            "global_model_resolve",
            count_prefix(keys, "global_model:resolve:"),
        ),
    ]);
    let total = breakdown.values().sum::<usize>();
    json!({
        "available": true,
        "backend": backend,
        "ttl_seconds": 300,
        "total_keys": total,
        "breakdown": breakdown,
        "mappings": [],
        "provider_model_mappings": Value::Null,
        "unmapped": Value::Null,
    })
}

pub(super) async fn build_admin_monitoring_model_mapping_stats_response(
    state: &AdminAppState<'_>,
) -> Result<Response<Body>, GatewayError> {
    let keys = list_cache_inventory_keys(state, MAPPING_PREFIXES).await?;
    let data = model_mapping_stats(state.runtime_state().backend_kind().as_str(), &keys);
    Ok(Json(json!({"status": "ok", "data": data})).into_response())
}

pub(super) async fn build_admin_monitoring_redis_cache_categories_response(
    state: &AdminAppState<'_>,
    context: &AdminRequestContext<'_>,
) -> Result<Response<Body>, GatewayError> {
    let include_mapping = query_param_value(
        context.request_query_string.as_deref(),
        "include_model_mapping",
    )
    .as_deref()
        == Some("true");
    let mut prefixes: Vec<_> = ADMIN_MONITORING_REDIS_CACHE_CATEGORIES
        .iter()
        .map(|(_, _, pattern, _)| pattern.trim_end_matches('*'))
        .collect();
    if include_mapping {
        prefixes.extend_from_slice(MAPPING_PREFIXES);
    }
    let (keys, diagnostics) =
        tokio::try_join!(list_cache_inventory_keys(state, &prefixes), async {
            state
                .runtime_state()
                .redis_diagnostics()
                .await
                .map_err(|err| GatewayError::Internal(format!("redis diagnostics failed: {err}")))
        })?;
    let backend = state.runtime_state().backend_kind().as_str();
    let mut categories = Vec::with_capacity(ADMIN_MONITORING_REDIS_CACHE_CATEGORIES.len());
    let mut total_keys = 0usize;
    for (key, name, pattern, description) in ADMIN_MONITORING_REDIS_CACHE_CATEGORIES {
        let count = count_prefix(&keys, pattern.trim_end_matches('*'));
        total_keys += count;
        categories.push(json!({
            "key": key,
            "name": name,
            "pattern": pattern,
            "description": description,
            "count": count,
        }));
    }
    let mut data = json!({
        "available": true,
        "backend": backend,
        "categories": categories,
        "total_keys": total_keys,
        "diagnostics": diagnostics,
    });
    if include_mapping {
        data["model_mapping"] = model_mapping_stats(backend, &keys);
    }
    Ok(Json(json!({"status": "ok", "data": data})).into_response())
}
