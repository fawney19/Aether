use super::keys::{
    pool_cooldown_index_key, pool_cooldown_key, pool_cooldown_keys, pool_cost_keys,
    pool_latency_keys, pool_lru_key, pool_sticky_key, pool_sticky_pattern,
};
use crate::demand::{provider_pool_burst_pending, read_provider_pool_demand_snapshot};
use crate::pool_probe_max_keys_per_provider;
use crate::provider_pool_cache_affinity_enabled;
use crate::{
    provider_pool_quota_probe_active_members_key, ProviderPoolConfig, ProviderPoolRuntimeState,
};
use aether_runtime_state::{DataLayerError, RuntimeState, ScoreWindowU64Stats};
use aether_scheduling_pool::normalize_enabled_pool_presets;
use futures_util::future::join_all;
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::{info, warn};

const DEFAULT_POOL_RUNTIME_WINDOW_METRIC_KEY_LIMIT: usize = 512;
const MAX_POOL_RUNTIME_WINDOW_METRIC_KEY_LIMIT: usize = 10_000;
const POOL_RUNTIME_WINDOW_METRIC_KEY_LIMIT_ENV: &str =
    "AETHER_GATEWAY_ADMIN_POOL_RUNTIME_WINDOW_METRIC_KEY_LIMIT";

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn should_load_active_probe_members(pool_config: &ProviderPoolConfig) -> bool {
    pool_config.probing_enabled
}

fn pool_runtime_window_metric_key_limit() -> usize {
    std::env::var(POOL_RUNTIME_WINDOW_METRIC_KEY_LIMIT_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_POOL_RUNTIME_WINDOW_METRIC_KEY_LIMIT)
        .clamp(1, MAX_POOL_RUNTIME_WINDOW_METRIC_KEY_LIMIT)
}

fn bounded_runtime_window_metric_key_ids(key_ids: &[String], limit: usize) -> &[String] {
    let end = key_ids.len().min(limit.max(1));
    &key_ids[..end]
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PoolRuntimeReadPurpose {
    Admin,
    Scheduling,
}

fn scheduling_window_metrics(pool_config: &ProviderPoolConfig) -> (bool, bool) {
    let active = normalize_enabled_pool_presets(&pool_config.scheduling_presets);
    let cost = pool_config.cost_limit_per_key_tokens.is_some()
        || active
            .iter()
            .any(|preset| matches!(preset.as_str(), "cost_first" | "quota_balanced"));
    let latency = active.iter().any(|preset| preset == "latency_first");
    (cost, latency)
}

async fn read_window_stats(
    runtime: &RuntimeState,
    keys: &[String],
    min_score: f64,
) -> Vec<ScoreWindowU64Stats> {
    let aggregates = match runtime.score_window_u64_stats_by_min(keys, min_score).await {
        Ok(values) => values,
        Err(err) => {
            warn!(
                "gateway provider pool: bounded window aggregation failed, using exact range reads: {err:?}"
            );
            vec![None; keys.len()]
        }
    };
    join_all(keys.iter().zip(aggregates).map(|(key, stats)| async move {
        match stats {
            Some(stats) => stats,
            // Large windows and failed aggregation retain the original exact
            // read. A missing aggregate must never be treated as zero cost.
            None => {
                let members = runtime
                    .score_range_by_min(key, min_score)
                    .await
                    .unwrap_or_default();
                ScoreWindowU64Stats::from_members(members.iter().map(String::as_str))
            }
        }
    }))
    .await
}

pub async fn read_provider_pool_sticky_bound_key_id(
    runtime: &RuntimeState,
    provider_id: &str,
    pool_config: &ProviderPoolConfig,
    sticky_session_token: Option<&str>,
) -> Option<String> {
    if pool_config.sticky_session_ttl_seconds == 0
        || !provider_pool_cache_affinity_enabled(pool_config)
    {
        return None;
    }
    let sticky_session_token = sticky_session_token
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let sticky_key = pool_sticky_key(provider_id, sticky_session_token);
    let bound_key_id = runtime.kv_get(&sticky_key).await.ok().flatten()?;
    let cooldown_key = pool_cooldown_key(provider_id, &bound_key_id);
    match runtime.kv_exists(&cooldown_key).await {
        Ok(false) => {
            let _ = runtime
                .key_expire(
                    &sticky_key,
                    std::time::Duration::from_secs(pool_config.sticky_session_ttl_seconds),
                )
                .await;
            Some(bound_key_id)
        }
        Ok(true) => {
            let _ = runtime.kv_delete(&sticky_key).await;
            None
        }
        Err(err) => {
            warn!(
                "gateway admin provider pool: failed to validate sticky cooldown for provider {provider_id}: {:?}",
                err
            );
            Some(bound_key_id)
        }
    }
}

pub async fn read_admin_provider_pool_cooldown_counts(
    runtime: &RuntimeState,
    provider_ids: &[String],
) -> BTreeMap<String, usize> {
    join_all(provider_ids.iter().map(|provider_id| async move {
        let count = runtime
            .set_len(&pool_cooldown_index_key(provider_id))
            .await
            .unwrap_or(0);
        (provider_id.clone(), count)
    }))
    .await
    .into_iter()
    .collect()
}

pub async fn read_admin_provider_pool_runtime_state(
    runtime: &RuntimeState,
    provider_id: &str,
    key_ids: &[String],
    pool_config: &ProviderPoolConfig,
    sticky_session_token: Option<&str>,
) -> ProviderPoolRuntimeState {
    read_provider_pool_runtime_state(
        runtime,
        provider_id,
        key_ids,
        pool_config,
        sticky_session_token,
        PoolRuntimeReadPurpose::Admin,
    )
    .await
}

pub async fn read_provider_pool_scheduling_runtime_state(
    runtime: &RuntimeState,
    provider_id: &str,
    key_ids: &[String],
    pool_config: &ProviderPoolConfig,
    sticky_session_token: Option<&str>,
) -> ProviderPoolRuntimeState {
    read_provider_pool_runtime_state(
        runtime,
        provider_id,
        key_ids,
        pool_config,
        sticky_session_token,
        PoolRuntimeReadPurpose::Scheduling,
    )
    .await
}

async fn read_provider_pool_runtime_state(
    runtime: &RuntimeState,
    provider_id: &str,
    key_ids: &[String],
    pool_config: &ProviderPoolConfig,
    sticky_session_token: Option<&str>,
    purpose: PoolRuntimeReadPurpose,
) -> ProviderPoolRuntimeState {
    let include_admin_metrics = purpose == PoolRuntimeReadPurpose::Admin;
    let mut state = ProviderPoolRuntimeState::default();
    let cooldown_keys = pool_cooldown_keys(provider_id, key_ids);
    let metric_key_limit = if include_admin_metrics {
        pool_runtime_window_metric_key_limit()
    } else {
        key_ids.len()
    };
    // The admin display cap must not hide a candidate's strict cost limit.
    let metric_key_ids = bounded_runtime_window_metric_key_ids(key_ids, metric_key_limit);
    if metric_key_ids.len() < key_ids.len() {
        info!(
            event_name = "admin_pool_runtime_window_metrics_truncated",
            log_type = "event",
            provider_id,
            total_key_count = key_ids.len(),
            scanned_key_count = metric_key_ids.len(),
            metric_key_limit,
            "gateway limited admin pool runtime cost/latency window reads"
        );
    }
    let (load_cost, load_latency) = if include_admin_metrics {
        (true, true)
    } else {
        scheduling_window_metrics(pool_config)
    };
    let cost_keys = if load_cost {
        pool_cost_keys(provider_id, metric_key_ids)
    } else {
        Vec::new()
    };
    let latency_keys = if load_latency {
        pool_latency_keys(provider_id, metric_key_ids)
    } else {
        Vec::new()
    };
    let sticky_sessions_enabled = pool_config.sticky_session_ttl_seconds > 0
        && provider_pool_cache_affinity_enabled(pool_config);

    state.scheduling.sticky_bound_key_id = read_provider_pool_sticky_bound_key_id(
        runtime,
        provider_id,
        pool_config,
        sticky_session_token,
    )
    .await;

    if include_admin_metrics && sticky_sessions_enabled {
        let sticky_keys = runtime
            .scan_keys(&pool_sticky_pattern(provider_id), 200)
            .await
            .unwrap_or_default();
        state.total_sticky_sessions = sticky_keys.len();
        if !sticky_keys.is_empty() {
            let raw_keys = sticky_keys
                .iter()
                .map(|key| runtime.strip_namespace(key).to_string())
                .collect::<Vec<_>>();
            if let Ok(values) = runtime.kv_get_many(&raw_keys).await {
                for bound_key_id in values.into_iter().flatten() {
                    *state
                        .sticky_sessions_by_key
                        .entry(bound_key_id)
                        .or_insert(0) += 1;
                }
            }
        }
    }

    if should_load_active_probe_members(pool_config) {
        let set_key = provider_pool_quota_probe_active_members_key(provider_id);
        if include_admin_metrics {
            state.active_probe_member_ids = runtime
                .set_members(&set_key)
                .await
                .unwrap_or_default()
                .into_iter()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .collect();
        } else {
            match runtime.set_membership(&set_key, key_ids).await {
                Ok((total, hits)) => {
                    state.active_probe_member_ids = key_ids
                        .iter()
                        .zip(hits)
                        .filter(|(_, hit)| *hit)
                        .map(|(id, _)| id.clone())
                        .collect();
                    state.active_probe_off_page =
                        total.saturating_sub(state.active_probe_member_ids.len());
                }
                Err(err) => warn!(
                    provider_id,
                    error = ?err,
                    "failed to read active probe membership for scheduled candidates"
                ),
            }
        }
    }

    if include_admin_metrics || pool_config.probing_enabled {
        let demand_snapshot = read_provider_pool_demand_snapshot(
            runtime,
            provider_id,
            key_ids.len(),
            pool_probe_max_keys_per_provider(),
        )
        .await;
        state.provider_in_flight = demand_snapshot.in_flight;
        state.provider_ema_in_flight = demand_snapshot.ema_in_flight;
        state.provider_desired_hot = if pool_config.probing_enabled {
            demand_snapshot.desired_hot
        } else {
            0
        };
        state.provider_burst_pending =
            pool_config.probing_enabled && provider_pool_burst_pending(runtime, provider_id).await;
    }

    if !cooldown_keys.is_empty() {
        let cooldown_reasons = runtime
            .kv_get_many(&cooldown_keys)
            .await
            .unwrap_or_else(|_| vec![None; cooldown_keys.len()]);
        for (key_id, (cooldown_key, reason)) in key_ids
            .iter()
            .zip(cooldown_keys.iter().zip(cooldown_reasons))
        {
            if let Some(reason) = reason {
                state
                    .scheduling
                    .cooldown_reason_by_key
                    .insert(key_id.clone(), reason);
                if include_admin_metrics {
                    if let Ok(Some(ttl)) = runtime.kv_ttl_seconds(cooldown_key).await {
                        if let Ok(ttl_seconds) = u64::try_from(ttl) {
                            if ttl_seconds > 0 {
                                state
                                    .cooldown_ttl_by_key
                                    .insert(key_id.clone(), ttl_seconds);
                            }
                        }
                    }
                }
            }
        }
    }

    let now = current_unix_secs();
    let cost_window_start = now.saturating_sub(pool_config.cost_window_seconds) as f64;
    let latency_window_start = now.saturating_sub(pool_config.latency_window_seconds) as f64;
    let (cost_results, latency_results) = tokio::join!(
        read_window_stats(runtime, &cost_keys, cost_window_start),
        read_window_stats(runtime, &latency_keys, latency_window_start),
    );
    for (key_id, stats) in metric_key_ids.iter().zip(cost_results) {
        if stats.sum > 0 {
            state
                .scheduling
                .cost_window_usage_by_key
                .insert(key_id.clone(), stats.sum);
        }
    }

    for (key_id, stats) in metric_key_ids.iter().zip(latency_results) {
        if stats.positive_count == 0 {
            continue;
        }
        let average = stats.sum as f64 / stats.positive_count as f64;
        if average.is_finite() && average >= 0.0 {
            state
                .scheduling
                .latency_avg_ms_by_key
                .insert(key_id.clone(), average);
        }
    }

    if (pool_config.lru_enabled
        || pool_config
            .scheduling_presets
            .iter()
            .any(|item| item.enabled))
        && !key_ids.is_empty()
    {
        if let Ok(scores) = runtime
            .score_many(&pool_lru_key(provider_id), key_ids)
            .await
        {
            for (key_id, score) in key_ids.iter().zip(scores) {
                if let Some(score) = score {
                    state
                        .scheduling
                        .lru_score_by_key
                        .insert(key_id.clone(), score);
                }
            }
        }
    }

    state
}

pub async fn read_admin_provider_pool_cooldown_count(
    runtime: &RuntimeState,
    provider_id: &str,
) -> usize {
    runtime
        .set_len(&pool_cooldown_index_key(provider_id))
        .await
        .unwrap_or(0)
}

pub async fn read_admin_provider_pool_cooldown_key_ids(
    runtime: &RuntimeState,
    provider_id: &str,
) -> Vec<String> {
    runtime
        .set_members(&pool_cooldown_index_key(provider_id))
        .await
        .unwrap_or_default()
}

pub async fn read_provider_pool_key_cooldown_reason(
    runtime: &RuntimeState,
    provider_id: &str,
    key_id: &str,
) -> Result<Option<String>, DataLayerError> {
    runtime
        .kv_get(&pool_cooldown_key(provider_id, key_id))
        .await
}

#[cfg(test)]
mod tests;
