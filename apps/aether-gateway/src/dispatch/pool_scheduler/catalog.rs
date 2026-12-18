//! Adapt catalog snapshots to the signals consumed by the pool policy.

use super::config::{pool_config_for_candidate, POOL_SERVICE};
use super::PoolCatalogKeyContext;
use crate::execution::serving::{EligibleLocalExecutionCandidate, PlannerAppState};
use crate::infrastructure::clock::current_unix_ms;
use crate::observability::stage_metrics::observe_gateway_stage_ms;
use crate::providers::catalog::{parse_catalog_auth_config_json, provider_key_health_summary};
use aether_data_contracts::repository::provider_catalog::StoredProviderCatalogKey;
use aether_provider_pool::ProviderPoolService;
use aether_scheduling_runtime::ProviderPoolConfig;
use std::collections::{btree_map::Entry, BTreeMap, BTreeSet};
use tracing::warn;

pub(super) async fn read_pool_catalog_key_contexts_by_id(
    state: PlannerAppState<'_>,
    candidates: &[EligibleLocalExecutionCandidate],
    provider_model_name: Option<&str>,
    effective_pool_config: Option<&ProviderPoolConfig>,
) -> BTreeMap<String, PoolCatalogKeyContext> {
    let mut key_ids = Vec::new();
    let mut provider_type_by_key_id = BTreeMap::<String, String>::new();
    let mut reserve_minimum_quota_key_ids = BTreeSet::new();

    for candidate in candidates {
        let Some(reserve_minimum_quota) = effective_pool_config
            .map(|config| config.reserve_minimum_quota)
            .or_else(|| {
                pool_config_for_candidate(candidate).map(|config| config.reserve_minimum_quota)
            })
        else {
            continue;
        };
        let key_id = candidate.candidate.key_id.clone();
        if reserve_minimum_quota {
            reserve_minimum_quota_key_ids.insert(key_id.clone());
        }
        if let Entry::Vacant(entry) = provider_type_by_key_id.entry(key_id.clone()) {
            entry.insert(candidate.transport.provider.provider_type.clone());
            key_ids.push(key_id);
        }
    }

    if key_ids.is_empty() {
        return BTreeMap::new();
    }

    let catalog_started_at = std::time::Instant::now();
    let keys = state
        .app()
        .read_provider_catalog_keys_by_ids(&key_ids)
        .await;
    observe_gateway_stage_ms(
        "pool_catalog_load",
        catalog_started_at.elapsed().as_millis() as u64,
    );
    let keys = match keys {
        Ok(keys) => keys,
        Err(err) => {
            warn!(
                error = ?err,
                key_count = key_ids.len(),
                "gateway pool scheduler: failed to read catalog key metadata"
            );
            // Do not fail open when the quota metadata read is unavailable. A
            // missing context must never turn an exhausted account into an
            // eligible candidate and produce another upstream 429. The caller
            // treats this marker as a pool quota skip and the next request will
            // retry the metadata read.
            return key_ids
                .into_iter()
                .map(|key_id| {
                    (
                        key_id,
                        PoolCatalogKeyContext {
                            quota_hard_blocked: true,
                            ..PoolCatalogKeyContext::default()
                        },
                    )
                })
                .collect();
        }
    };

    let mut contexts = keys
        .into_iter()
        .map(|key| {
            let provider_type = provider_type_by_key_id
                .get(&key.id)
                .map(String::as_str)
                .unwrap_or_default();
            let mut context = build_pool_catalog_key_context(
                state,
                &POOL_SERVICE,
                &key,
                provider_type,
                provider_model_name,
            );
            let reserve_reached = reserve_minimum_quota_key_ids.contains(&key.id)
                && aether_provider_pool::provider_pool_key_minimum_quota_reached(
                    &key,
                    provider_type,
                    provider_model_name,
                );
            context.quota_exhausted |= reserve_reached;
            context.quota_hard_blocked |= reserve_reached;
            (key.id.clone(), context)
        })
        .collect::<BTreeMap<_, _>>();
    // A key can disappear between the candidate-row and catalog reads. Keep
    // the snapshot non-empty and fail closed for those IDs so the caller does
    // not interpret an incomplete read as "all accounts are healthy".
    for key_id in key_ids {
        contexts
            .entry(key_id)
            .or_insert_with(|| PoolCatalogKeyContext {
                quota_hard_blocked: true,
                ..PoolCatalogKeyContext::default()
            });
    }
    contexts
}

pub(super) fn build_pool_catalog_key_context(
    state: PlannerAppState<'_>,
    provider_pool_service: &ProviderPoolService,
    key: &StoredProviderCatalogKey,
    provider_type: &str,
    provider_model_name: Option<&str>,
) -> PoolCatalogKeyContext {
    let (health_score, _, _, _, _) = provider_key_health_summary(key);
    let health_score = key
        .health_by_format
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .filter(|payload| !payload.is_empty())
        .map(|_| health_score);
    let latency_avg_ms = key
        .success_count
        .filter(|count| *count > 0)
        .zip(key.total_response_time_ms)
        .map(|(success_count, total_response_time_ms)| {
            total_response_time_ms as f64 / f64::from(success_count)
        })
        .filter(|value| value.is_finite() && *value >= 0.0);

    let auth_config = parse_catalog_auth_config_json(state.app(), key);
    let mut signals = provider_pool_service.member_signals(
        provider_type,
        key,
        auth_config.as_ref(),
        provider_model_name,
    );
    signals.account_blocked |= aether_provider_pool::provider_pool_key_is_known_banned(key);
    signals.account_blocked |=
        pool_key_requires_reauth_for_scheduling(key, current_unix_ms().saturating_div(1000));
    signals.health_score = health_score;
    signals.latency_avg_ms = latency_avg_ms;
    signals.catalog_lru_score = Some(key.last_used_at_unix_secs.unwrap_or(0) as f64);
    signals
}

pub(super) fn pool_key_requires_reauth_for_scheduling(
    key: &StoredProviderCatalogKey,
    now_unix_secs: u64,
) -> bool {
    if !key.auth_type.trim().eq_ignore_ascii_case("oauth") {
        return false;
    }

    let invalid_reason = key
        .oauth_invalid_reason
        .as_deref()
        .map(str::trim)
        .unwrap_or_default();
    if !invalid_reason.is_empty() {
        let account_state = aether_provider_pool::status::resolve_pool_account_state(
            None,
            key.upstream_metadata.as_ref(),
            Some(invalid_reason),
        );
        if account_state.blocked && !account_state.recoverable {
            return true;
        }
        if pool_oauth_reason_has_tag(invalid_reason, "[ACCOUNT_BLOCK]") {
            return true;
        }
        if pool_oauth_reason_has_tag(invalid_reason, "[REQUEST_FAILED]") {
            return false;
        }
        if pool_oauth_reason_has_tag(invalid_reason, "[REFRESH_FAILED]") {
            return key
                .expires_at_unix_secs
                .is_none_or(|expires_at| expires_at == 0 || expires_at <= now_unix_secs);
        }
        if pool_oauth_reason_has_tag(invalid_reason, "[OAUTH_EXPIRED]") {
            return false;
        }
        return true;
    }

    key.oauth_invalid_at_unix_secs.is_some()
}

fn pool_oauth_reason_has_tag(reason: &str, tag: &str) -> bool {
    reason
        .lines()
        .map(str::trim)
        .any(|line| line.starts_with(tag))
}
