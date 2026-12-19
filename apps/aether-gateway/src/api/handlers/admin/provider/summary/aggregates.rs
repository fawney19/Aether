use super::value::build_admin_provider_summary_value;
use crate::api::handlers::admin::request::AdminAppState;
use crate::api::handlers::shared::console::Pagination;
use crate::GatewayError;
use aether_data_contracts::repository::provider_catalog::{
    StoredProviderCatalogEndpoint, StoredProviderCatalogKey,
};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) async fn build_admin_provider_summary_payload(
    state: &AdminAppState<'_>,
    provider_id: &str,
) -> Result<Option<serde_json::Value>, GatewayError> {
    let state = state.as_ref();
    if !state.has_provider_catalog_data_reader() {
        return Err(GatewayError::Internal(
            "Admin provider catalog data unavailable".to_string(),
        ));
    }

    let provider_ids = vec![provider_id.to_string()];
    let Some(provider) = state
        .read_provider_catalog_providers_by_ids(&provider_ids)
        .await?
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    let (
        endpoints_result,
        keys_result,
        quota_snapshot_result,
        model_stats_result,
        active_global_model_ids_result,
    ) = tokio::join!(
        state.list_provider_catalog_endpoints_by_provider_ids(&provider_ids),
        state.list_provider_catalog_key_summaries_by_provider_ids(&provider_ids),
        state.read_provider_quota_snapshot(provider_id),
        state.list_provider_model_stats(&provider_ids),
        state.list_active_global_model_ids_by_provider_ids(&provider_ids),
    );
    let endpoints = endpoints_result?;
    let keys = keys_result?;
    let quota_snapshot = quota_snapshot_result.ok().flatten();
    let model_stats = model_stats_result
        .ok()
        .unwrap_or_default()
        .into_iter()
        .find(|stats| stats.provider_id == provider_id);
    let active_global_model_ids = active_global_model_ids_result
        .ok()
        .unwrap_or_default()
        .into_iter()
        .filter(|row| row.provider_id == provider_id)
        .map(|row| row.global_model_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let now_unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    Ok(Some(build_admin_provider_summary_value(
        &provider,
        &endpoints,
        &keys,
        quota_snapshot.as_ref(),
        model_stats.as_ref(),
        active_global_model_ids,
        now_unix_secs,
    )))
}

pub(crate) struct ProviderSummaryQuery {
    pub page: usize,
    pub page_size: usize,
    pub search: String,
    pub status: String,
    pub api_format: String,
    pub model_id: String,
    pub options_only: bool,
    pub require_active_endpoint: bool,
}

pub(crate) async fn build_admin_providers_summary_payload(
    state: &AdminAppState<'_>,
    query: ProviderSummaryQuery,
) -> Option<serde_json::Value> {
    let ProviderSummaryQuery {
        page,
        page_size,
        search,
        status,
        api_format,
        model_id,
        options_only,
        require_active_endpoint,
    } = query;
    let state = state.as_ref();
    if !state.has_provider_catalog_data_reader() {
        return None;
    }

    let normalized_search = search.trim().to_ascii_lowercase();
    let search_keywords = normalized_search
        .split_whitespace()
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    let normalized_status = status.trim().to_ascii_lowercase();
    let normalized_api_format = api_format.trim();
    let normalized_model_id = model_id.trim();
    let requires_api_format_filter =
        normalized_api_format != "all" && !normalized_api_format.is_empty();
    let requires_model_filter = normalized_model_id != "all" && !normalized_model_id.is_empty();

    let mut providers = state.list_provider_catalog_providers(false).await.ok()?;
    let need_endpoints = requires_api_format_filter || require_active_endpoint;
    let all_provider_ids = if need_endpoints || requires_model_filter {
        providers
            .iter()
            .map(|provider| provider.id.clone())
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let all_endpoints = if !need_endpoints || all_provider_ids.is_empty() {
        Vec::new()
    } else {
        state
            .list_provider_catalog_endpoints_by_provider_ids(&all_provider_ids)
            .await
            .ok()?
    };
    let active_global_model_refs = if !requires_model_filter || all_provider_ids.is_empty() {
        Vec::new()
    } else {
        state
            .list_active_global_model_ids_by_provider_ids(&all_provider_ids)
            .await
            .ok()
            .unwrap_or_default()
    };

    let mut api_formats_by_provider = BTreeMap::<String, BTreeSet<String>>::new();
    let mut with_active_endpoint = BTreeSet::new();
    for endpoint in all_endpoints {
        if require_active_endpoint && endpoint.is_active {
            with_active_endpoint.insert(endpoint.provider_id.clone());
        }
        if !requires_api_format_filter {
            continue;
        }
        api_formats_by_provider
            .entry(endpoint.provider_id.clone())
            .or_default()
            .insert(endpoint.api_format.clone());
    }
    let mut active_global_model_ids_by_provider = BTreeMap::<String, BTreeSet<String>>::new();
    for row in active_global_model_refs {
        active_global_model_ids_by_provider
            .entry(row.provider_id)
            .or_default()
            .insert(row.global_model_id);
    }

    providers.retain(|provider| {
        if !search_keywords.is_empty() {
            let provider_name = provider.name.to_ascii_lowercase();
            if !search_keywords
                .iter()
                .all(|keyword| provider_name.contains(keyword))
            {
                return false;
            }
        }

        match normalized_status.as_str() {
            "active" if !provider.is_active => return false,
            "inactive" if provider.is_active => return false,
            _ => {}
        }

        if require_active_endpoint && !with_active_endpoint.contains(&provider.id) {
            return false;
        }

        if requires_api_format_filter
            && !api_formats_by_provider
                .get(&provider.id)
                .is_some_and(|items| items.contains(normalized_api_format))
        {
            return false;
        }

        if requires_model_filter
            && !active_global_model_ids_by_provider
                .get(&provider.id)
                .is_some_and(|items| items.contains(normalized_model_id))
        {
            return false;
        }

        true
    });

    providers.sort_by(|left, right| {
        right
            .is_active
            .cmp(&left.is_active)
            .then_with(|| left.provider_priority.cmp(&right.provider_priority))
            .then_with(|| left.created_at_unix_ms.cmp(&right.created_at_unix_ms))
            .then_with(|| left.id.cmp(&right.id))
    });

    let total = providers.len();
    let offset = page.saturating_sub(1).saturating_mul(page_size);
    let providers = providers
        .into_iter()
        .skip(offset)
        .take(page_size)
        .collect::<Vec<_>>();
    let response = |items: Vec<serde_json::Value>| {
        json!({
            "total": total,
            "page": page,
            "page_size": page_size,
            "pagination": Pagination::page(total as u64, page, page_size),
            "items": items,
        })
    };
    // A picker needs only identity and status. Do not fetch key or model
    // statistics, or serialize provider configuration, for these rows.
    if options_only {
        return Some(response(
            providers
                .into_iter()
                .map(|provider| {
                    json!({
                        "id": provider.id,
                        "name": provider.name,
                        "is_active": provider.is_active,
                    })
                })
                .collect(),
        ));
    }
    let provider_ids = providers
        .iter()
        .map(|provider| provider.id.clone())
        .collect::<Vec<_>>();
    let (endpoints, keys, model_stats, page_active_global_model_refs) = if provider_ids.is_empty() {
        (Vec::new(), Vec::new(), Vec::new(), Vec::new())
    } else {
        let (endpoints_result, keys_result, model_stats_result, active_global_model_refs_result) = tokio::join!(
            state.list_provider_catalog_endpoints_by_provider_ids(&provider_ids),
            state.list_provider_catalog_key_summaries_by_provider_ids(&provider_ids),
            state.list_provider_model_stats(&provider_ids),
            state.list_active_global_model_ids_by_provider_ids(&provider_ids),
        );
        (
            endpoints_result.ok()?,
            keys_result.ok()?,
            model_stats_result.ok().unwrap_or_default(),
            active_global_model_refs_result.ok().unwrap_or_default(),
        )
    };
    let mut endpoints_by_provider = BTreeMap::<String, Vec<StoredProviderCatalogEndpoint>>::new();
    for endpoint in endpoints {
        endpoints_by_provider
            .entry(endpoint.provider_id.clone())
            .or_default()
            .push(endpoint);
    }
    let mut keys_by_provider = BTreeMap::<String, Vec<StoredProviderCatalogKey>>::new();
    for key in keys {
        keys_by_provider
            .entry(key.provider_id.clone())
            .or_default()
            .push(key);
    }
    let model_stats_by_provider = model_stats
        .into_iter()
        .map(|stats| (stats.provider_id.clone(), stats))
        .collect::<BTreeMap<_, _>>();
    let mut active_global_model_ids_by_provider = BTreeMap::<String, BTreeSet<String>>::new();
    for row in page_active_global_model_refs {
        active_global_model_ids_by_provider
            .entry(row.provider_id)
            .or_default()
            .insert(row.global_model_id);
    }
    let now_unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut items = Vec::with_capacity(providers.len());
    for provider in providers {
        let active_global_model_ids = active_global_model_ids_by_provider
            .get(&provider.id)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .collect::<Vec<_>>();
        items.push(build_admin_provider_summary_value(
            &provider,
            endpoints_by_provider
                .get(&provider.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]),
            keys_by_provider
                .get(&provider.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]),
            None,
            model_stats_by_provider.get(&provider.id),
            active_global_model_ids,
            now_unix_secs,
        ));
    }

    Some(response(items))
}
