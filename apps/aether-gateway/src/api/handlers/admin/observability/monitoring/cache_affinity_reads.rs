use super::cache::{cache_config, cache_stats};
use super::cache_identity::{
    admin_monitoring_find_user_summary_by_id, admin_monitoring_list_export_api_key_records_by_ids,
    admin_monitoring_load_affinity_identity_maps, find_cache_user, resolve_cache_target,
    user_affinity_keys, CacheTarget,
};
use super::cache_payloads::{
    admin_monitoring_cache_affinity_sort_value, admin_monitoring_masked_provider_key_prefix,
    admin_monitoring_masked_user_api_key_prefix,
};
use super::cache_route_helpers::{
    admin_monitoring_cache_affinity_not_found_response,
    admin_monitoring_cache_affinity_user_identifier_from_path,
    parse_admin_monitoring_keyword_filter,
};
use super::cache_store::build_admin_monitoring_cache_snapshot;
use super::cache_store::{
    list_admin_monitoring_cache_affinity_records,
    list_admin_monitoring_cache_affinity_records_by_affinity_keys,
};
use super::cache_types::AdminMonitoringCacheAffinityRecord as Affinity;
use super::route_filters::{parse_admin_monitoring_limit, parse_admin_monitoring_offset};
use crate::api::handlers::admin::request::{AdminAppState, AdminRequestContext};
use crate::api::handlers::admin::shared::query_param_value;
use crate::api::handlers::shared::console::Pagination;
use crate::GatewayError;
use aether_admin::observability::monitoring::admin_monitoring_bad_request_response;
use axum::{
    body::Body,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

fn compare_affinities(left: &Affinity, right: &Affinity) -> std::cmp::Ordering {
    let expiry =
        |item: &Affinity| admin_monitoring_cache_affinity_sort_value(item.expire_at.as_ref());
    expiry(right)
        .total_cmp(&expiry(left))
        .then_with(|| left.raw_key.cmp(&right.raw_key))
}

// Partition at the page boundaries in linear time. Only the selected records
// need a full sort, even when the caller skips thousands of earlier entries.
fn ordered_page(records: &mut [Affinity], offset: usize, limit: usize) -> &[Affinity] {
    if offset >= records.len() || limit == 0 {
        return &[];
    }
    if offset > 0 {
        records.select_nth_unstable_by(offset, compare_affinities);
    }
    let tail = &mut records[offset..];
    if limit < tail.len() {
        tail.select_nth_unstable_by(limit, compare_affinities);
    }
    let count = limit.min(tail.len());
    tail[..count].sort_unstable_by(compare_affinities);
    &tail[..count]
}

pub(super) async fn build_admin_monitoring_cache_affinities_response(
    state: &AdminAppState<'_>,
    request_context: &AdminRequestContext<'_>,
) -> Result<Response<Body>, GatewayError> {
    let limit = match parse_admin_monitoring_limit(request_context.request_query_string.as_deref())
    {
        Ok(value) => value,
        Err(detail) => return Ok(admin_monitoring_bad_request_response(detail)),
    };
    let offset =
        match parse_admin_monitoring_offset(request_context.request_query_string.as_deref()) {
            Ok(value) => value,
            Err(detail) => return Ok(admin_monitoring_bad_request_response(detail)),
        };
    let keyword =
        parse_admin_monitoring_keyword_filter(request_context.request_query_string.as_deref());

    let query = request_context.request_query_string.as_deref();
    let include_summary = query_param_value(query, "include_summary").as_deref() == Some("true");
    let mut records = list_admin_monitoring_cache_affinity_records(state).await?;
    if query_param_value(query, "active_only").as_deref() == Some("true") {
        let now = chrono::Utc::now().timestamp() as f64;
        records.retain(|item| {
            admin_monitoring_cache_affinity_sort_value(item.expire_at.as_ref()) > now
        });
    }
    let total_affinities = records.len();
    let (page, summary) = tokio::join!(
        affinity_page(state, records, keyword.as_deref(), offset, limit),
        async {
            if include_summary {
                Some(build_admin_monitoring_cache_snapshot(state, Some(total_affinities)).await)
            } else {
                None
            }
        }
    );
    let mut data = page?;
    if let Some(snapshot) = summary {
        data["config"] = cache_config();
        match snapshot {
            Ok(snapshot) => data["stats"] = cache_stats(&snapshot),
            Err(error) => tracing::warn!(?error, "cache statistics unavailable"),
        }
    }
    Ok(Json(json!({"status": "ok", "data": data})).into_response())
}

async fn affinity_page(
    state: &AdminAppState<'_>,
    mut records: Vec<Affinity>,
    keyword: Option<&str>,
    offset: usize,
    limit: usize,
) -> Result<serde_json::Value, GatewayError> {
    let mut matched_user_id = None;
    let mut direct_id = None;
    let mut identities = None;
    if let Some(value) = keyword {
        if records.iter().any(|record| record.affinity_key == value) {
            records.retain(|record| record.affinity_key == value);
            direct_id = Some(value);
        } else if let Some(user) = find_cache_user(state, value).await? {
            let ids = user_affinity_keys(state, &user).await?;
            records.retain(|record| ids.contains(&record.affinity_key));
            matched_user_id = Some(user.id);
        } else {
            // Fuzzy search needs labels across pages. Reuse these maps when rendering.
            let (keys, users) =
                admin_monitoring_load_affinity_identity_maps(state, &records).await?;
            let needle = value.to_ascii_lowercase();
            records.retain(|record| {
                let key = keys.get(&record.affinity_key);
                let user = key.and_then(|k| users.get(&k.user_id));
                [
                    Some(record.affinity_key.as_str()),
                    key.and_then(|k| k.name.as_deref()),
                    key.map(|k| k.user_id.as_str()),
                    user.map(|u| u.username.as_str()),
                    user.and_then(|u| u.email.as_deref()),
                    record.provider_id.as_deref(),
                    record.key_id.as_deref(),
                ]
                .into_iter()
                .flatten()
                .any(|field| field.to_ascii_lowercase().contains(&needle))
            });
            identities = Some((keys, users));
        }
    }
    let total = records.len();
    let page = ordered_page(&mut records, offset, limit);
    let (provider_ids, endpoint_ids, key_ids) = (
        distinct_ids(page.iter().filter_map(|item| item.provider_id.as_deref())),
        distinct_ids(page.iter().filter_map(|item| item.endpoint_id.as_deref())),
        distinct_ids(page.iter().filter_map(|item| item.key_id.as_deref())),
    );
    let ((api_key_by_id, user_by_id), providers, endpoints, keys) = tokio::try_join!(
        async {
            match identities {
                Some(known) => Ok(known),
                None => admin_monitoring_load_affinity_identity_maps(state, page).await,
            }
        },
        state.read_provider_catalog_providers_by_ids(&provider_ids),
        state.read_provider_catalog_endpoints_by_ids(&endpoint_ids),
        state.list_provider_catalog_keys_by_ids(&key_ids),
    )?;
    if let Some(id) = direct_id {
        matched_user_id = if page.is_empty() {
            admin_monitoring_list_export_api_key_records_by_ids(state, &[id.to_owned()])
                .await?
                .get(id)
                .map(|record| record.user_id.clone())
        } else {
            api_key_by_id.get(id).map(|record| record.user_id.clone())
        };
    }
    let provider_by_id = providers
        .iter()
        .map(|item| (&item.id, item))
        .collect::<BTreeMap<_, _>>();
    let endpoint_by_id = endpoints
        .iter()
        .map(|item| (&item.id, item))
        .collect::<BTreeMap<_, _>>();
    let key_by_id = keys
        .iter()
        .map(|item| (&item.id, item))
        .collect::<BTreeMap<_, _>>();
    let mut user_prefixes = BTreeMap::new();
    let mut key_prefixes = BTreeMap::new();
    let mut items = Vec::with_capacity(page.len());
    for affinity in page {
        let user_api_key = api_key_by_id.get(&affinity.affinity_key);
        let user_id = user_api_key.map(|item| &item.user_id);
        let user = user_id.and_then(|id| user_by_id.get(id));
        let provider = affinity
            .provider_id
            .as_ref()
            .and_then(|id| provider_by_id.get(id));
        let endpoint = affinity
            .endpoint_id
            .as_ref()
            .and_then(|id| endpoint_by_id.get(id));
        let key = affinity.key_id.as_ref().and_then(|id| key_by_id.get(id));

        let user_api_key_name = user_api_key.and_then(|item| item.name.as_deref());
        let user_api_key_prefix = user_api_key.and_then(|item| {
            user_prefixes
                .entry(&affinity.affinity_key)
                .or_insert_with(|| admin_monitoring_masked_user_api_key_prefix(state, item))
                .as_deref()
        });
        let provider_name = provider.map(|item| item.name.as_str());
        let endpoint_url = endpoint
            .map(|item| item.base_url.as_str())
            .filter(|value| !value.trim().is_empty());
        let key_name = key.map(|item| item.name.as_str());
        let key_prefix = key.and_then(|item| {
            key_prefixes
                .entry((&item.id, &affinity.provider_id))
                .or_insert_with(|| {
                    admin_monitoring_masked_provider_key_prefix(
                        state,
                        item,
                        provider
                            .map(|provider| provider.provider_type.as_str())
                            .unwrap_or(""),
                    )
                })
                .as_deref()
        });

        let username = user.map(|item| item.username.as_str());
        let email = user.and_then(|item| item.email.as_deref());

        items.push(json!({
            "affinity_key": affinity.affinity_key,
            "user_api_key_name": user_api_key_name,
            "user_api_key_prefix": user_api_key_prefix,
            "is_standalone": user_api_key.map(|item| item.is_standalone).unwrap_or(false),
            "user_id": user_id,
            "username": username,
            "email": email,
            "provider_id": affinity.provider_id,
            "provider_name": provider_name,
            "endpoint_id": affinity.endpoint_id,
            "endpoint_url": endpoint_url,
            "key_id": affinity.key_id,
            "key_name": key_name,
            "key_prefix": key_prefix,
            "rate_multipliers": key.and_then(|item| item.rate_multipliers.as_ref()),
            "global_model_id": affinity.model_name,
            "model_name": affinity.model_name,
            "model_display_name": serde_json::Value::Null,
            "client_family": affinity.client_family,
            "session_hash": affinity.session_hash,
            "api_format": affinity.api_format,
            "created_at": affinity.created_at,
            "expire_at": affinity.expire_at,
            "request_count": affinity.request_count,
            "request_count_known": affinity.request_count_known,
        }));
    }

    Ok(json!({
        "items": items,
        "meta": { "total": total, "limit": limit, "offset": offset, "count": page.len() },
        "matched_user_id": matched_user_id,
        "pagination": Pagination::offset(total as u64, limit, offset),
    }))
}

fn distinct_ids<'a>(ids: impl Iterator<Item = &'a str>) -> Vec<String> {
    ids.collect::<BTreeSet<_>>()
        .into_iter()
        .map(ToOwned::to_owned)
        .collect()
}

pub(super) async fn build_admin_monitoring_cache_affinity_response(
    state: &AdminAppState<'_>,
    request_context: &AdminRequestContext<'_>,
) -> Result<Response<Body>, GatewayError> {
    let Some(user_identifier) =
        admin_monitoring_cache_affinity_user_identifier_from_path(&request_context.request_path)
    else {
        return Ok(admin_monitoring_bad_request_response(
            "缺少 user_identifier",
        ));
    };
    let (target, keys) = resolve_cache_target(state, &user_identifier).await?;
    let filtered_affinities =
        list_admin_monitoring_cache_affinity_records_by_affinity_keys(state, &keys).await?;
    let (resolved_user_id, username, email) = match target {
        Some(CacheTarget::ApiKey { user_id, .. }) => {
            let user = admin_monitoring_find_user_summary_by_id(state, &user_id).await?;
            (
                Some(user_id),
                user.as_ref().map(|item| item.username.clone()),
                user.and_then(|item| item.email),
            )
        }
        Some(CacheTarget::User(user)) => (Some(user.id), Some(user.username), user.email),
        None if filtered_affinities.is_empty() => {
            return Ok(admin_monitoring_cache_affinity_not_found_response(
                &user_identifier,
            ));
        }
        None => (None, None, None),
    };

    if filtered_affinities.is_empty() {
        let display_name = username.clone().unwrap_or_else(|| user_identifier.clone());
        return Ok(Json(json!({
            "status": "not_found",
            "message": format!(
                "用户 {} ({}) 没有缓存亲和性",
                display_name,
                email.clone().unwrap_or_else(|| "null".to_string()),
            ),
            "user_info": {
                "user_id": resolved_user_id,
                "username": username,
                "email": email,
            },
            "affinities": [],
        }))
        .into_response());
    }

    let mut filtered_affinities = filtered_affinities;
    filtered_affinities.sort_unstable_by(compare_affinities);
    let affinities = filtered_affinities
        .into_iter()
        .map(|item| {
            json!({
                "provider_id": item.provider_id,
                "endpoint_id": item.endpoint_id,
                "key_id": item.key_id,
                "api_format": item.api_format,
                "model_name": item.model_name,
                "client_family": item.client_family,
                "session_hash": item.session_hash,
                "created_at": item.created_at,
                "expire_at": item.expire_at,
                "request_count": item.request_count,
                "request_count_known": item.request_count_known,
            })
        })
        .collect::<Vec<_>>();
    let total_endpoints = affinities.len();

    Ok(Json(json!({
        "status": "ok",
        "user_info": {
            "user_id": resolved_user_id,
            "username": username,
            "email": email,
        },
        "affinities": affinities,
        "total_endpoints": total_endpoints,
    }))
    .into_response())
}
