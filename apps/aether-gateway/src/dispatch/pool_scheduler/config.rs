//! Translate provider defaults and routing overrides into an effective ordering.

use crate::execution::serving::EligibleLocalExecutionCandidate;
use crate::infrastructure::clock::current_unix_ms;
use aether_data_contracts::repository::candidate_selection::StoredPoolKeyCandidateOrder;
use aether_provider_pool::ProviderPoolService;
use aether_scheduling_pool::PoolSchedulingPreset;
use aether_scheduling_routing::ResolvedRoutingPolicy;
use aether_scheduling_runtime::provider_pool_config_from_config_value;
use aether_scheduling_runtime::ProviderPoolConfig;
use std::sync::{atomic::AtomicU64, atomic::Ordering as AtomicOrdering};

// Adapters are stateless. No account, policy or runtime data lives in this registry.
pub(super) static POOL_SERVICE: std::sync::LazyLock<ProviderPoolService> =
    std::sync::LazyLock::new(ProviderPoolService::with_builtin_adapters);

static LOAD_BALANCE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(super) fn pool_config_for_candidate(
    candidate: &EligibleLocalExecutionCandidate,
) -> Option<ProviderPoolConfig> {
    provider_pool_config_from_config_value(candidate.transport.provider.config.as_ref())
}

pub(super) fn effective_pool_config_for_group(
    group: &EligibleLocalExecutionCandidate,
    routing_policy: Option<&ResolvedRoutingPolicy>,
) -> Option<ProviderPoolConfig> {
    let mut pool_config = pool_config_for_candidate(group)?;
    pool_config.apply_routing_policy(&group.candidate.provider_id, routing_policy);
    Some(pool_config)
}

pub(super) fn pool_key_candidate_order_for_group(
    group: &EligibleLocalExecutionCandidate,
    pool_config: Option<&ProviderPoolConfig>,
) -> StoredPoolKeyCandidateOrder {
    let Some(pool_config) = pool_config else {
        return StoredPoolKeyCandidateOrder::InternalPriority;
    };
    let active_presets = normalized_presets(pool_config, &group.transport.provider.provider_type);
    pool_config.candidate_order(&active_presets, pool_sort_seed)
}

pub(super) fn normalized_presets(
    pool_config: &ProviderPoolConfig,
    provider_type: &str,
) -> Vec<PoolSchedulingPreset> {
    POOL_SERVICE.normalize_scheduling_presets(provider_type, &pool_config.scheduling_presets)
}

pub(super) fn pool_sort_seed() -> String {
    let now_ms = current_unix_ms();
    let sequence = LOAD_BALANCE_SEQUENCE.fetch_add(1, AtomicOrdering::Relaxed);
    format!("{now_ms}:{sequence}")
}
