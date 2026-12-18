//! Active probe membership, eviction and replenishment.

use super::config::pool_config_for_candidate;
use super::{PoolCatalogKeyContext, PoolKeyCursor};
use crate::background::maintenance::spawn_pool_quota_probe_replenish_for_request;
use crate::execution::serving::{EligibleLocalExecutionCandidate, PlannerAppState};
use aether_scheduling_runtime::{
    provider_pool_quota_probe_active_members_key, ProviderPoolConfig, ProviderPoolRuntimeState,
};
use std::collections::{BTreeMap, BTreeSet};
use tracing::warn;

pub(super) async fn remove_active_probe_members_for_request(
    state: PlannerAppState<'_>,
    evicted_members_by_provider: &BTreeMap<String, BTreeSet<String>>,
) {
    remove_active_probe_members(state.app().clone(), evicted_members_by_provider).await;
}

pub(super) fn spawn_active_probe_member_evictions_for_request(
    state: PlannerAppState<'_>,
    evicted_members_by_provider: &BTreeMap<String, BTreeSet<String>>,
) {
    if evicted_members_by_provider.is_empty() {
        return;
    }
    let app = state.app().clone();
    let evicted_members_by_provider = evicted_members_by_provider.clone();
    tokio::spawn(async move {
        remove_active_probe_members(app, &evicted_members_by_provider).await;
    });
}

async fn remove_active_probe_members(
    app: crate::AppState,
    evicted_members_by_provider: &BTreeMap<String, BTreeSet<String>>,
) {
    for (provider_id, key_ids) in evicted_members_by_provider {
        let set_key = provider_pool_quota_probe_active_members_key(provider_id);
        for key_id in key_ids {
            if let Err(err) = app
                .runtime_state
                .as_ref()
                .set_remove(&set_key, key_id)
                .await
            {
                warn!(
                    event_name = "pool_active_probe_member_evict_failed",
                    log_type = "event",
                    provider_id,
                    key_id,
                    error = ?err,
                    "gateway pool scheduler failed to evict unschedulable active probe member"
                );
            }
        }
    }
}

pub(super) fn prune_unschedulable_active_probe_members_for_request(
    runtime_by_provider: &mut BTreeMap<String, ProviderPoolRuntimeState>,
    candidates: &[EligibleLocalExecutionCandidate],
    key_context_by_id: &BTreeMap<String, PoolCatalogKeyContext>,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut evicted = BTreeMap::<String, BTreeSet<String>>::new();
    for candidate in candidates {
        let Some(pool_config) = pool_config_for_candidate(candidate) else {
            continue;
        };
        if !should_enforce_active_probe_sealed_pool(&pool_config) {
            continue;
        }
        let provider_id = candidate.candidate.provider_id.as_str();
        let key_id = candidate.candidate.key_id.as_str();
        let Some(runtime) = runtime_by_provider.get_mut(provider_id) else {
            continue;
        };
        if !runtime.active_probe_member_ids.contains(key_id) {
            continue;
        }
        if !active_probe_member_is_unschedulable_for_request(
            &pool_config,
            runtime,
            key_id,
            key_context_by_id.get(key_id),
        ) {
            continue;
        }
        runtime.active_probe_member_ids.remove(key_id);
        evicted
            .entry(provider_id.to_string())
            .or_default()
            .insert(key_id.to_string());
    }
    evicted
}

fn active_probe_member_is_unschedulable_for_request(
    pool_config: &ProviderPoolConfig,
    runtime: &ProviderPoolRuntimeState,
    key_id: &str,
    key_context: Option<&PoolCatalogKeyContext>,
) -> bool {
    if runtime
        .scheduling
        .cooldown_reason_by_key
        .contains_key(key_id)
    {
        return true;
    }
    if pool_config.cost_limit_per_key_tokens.is_some_and(|limit| {
        runtime
            .scheduling
            .cost_window_usage_by_key
            .get(key_id)
            .copied()
            .unwrap_or(0)
            >= limit
    }) {
        return true;
    }
    key_context.is_some_and(|context| {
        context.account_blocked
            || (pool_config.skip_exhausted_accounts && context.quota_exhausted)
            || context.quota_hard_blocked
    })
}

impl PoolKeyCursor<'_> {
    pub(super) fn spawn_active_probe_member_eviction_and_replenish(
        &self,
        candidate: &EligibleLocalExecutionCandidate,
    ) {
        let Some(config) = pool_config_for_candidate(candidate) else {
            return;
        };
        if !should_enforce_active_probe_sealed_pool(&config) {
            return;
        }
        let provider_id = candidate.candidate.provider_id.as_str();
        let key_id = candidate.candidate.key_id.as_str();
        spawn_active_probe_member_evictions_for_request(
            self.state,
            &BTreeMap::from([(
                provider_id.to_string(),
                BTreeSet::from([key_id.to_string()]),
            )]),
        );
        let _ = spawn_pool_quota_probe_replenish_for_request(
            self.state.app().clone(),
            provider_id.to_string(),
        );
    }
}

pub(super) fn should_enforce_active_probe_sealed_pool(pool_config: &ProviderPoolConfig) -> bool {
    pool_config.probing_enabled
}

pub(super) fn should_trigger_active_probe_burst_for_request(
    pool_config: &ProviderPoolConfig,
    runtime: &ProviderPoolRuntimeState,
) -> bool {
    if !should_enforce_active_probe_sealed_pool(pool_config) {
        return false;
    }
    if runtime.provider_burst_pending {
        return false;
    }
    let active_count = runtime.active_probe_count();
    runtime.provider_desired_hot > 0 && active_count < runtime.provider_desired_hot
}
