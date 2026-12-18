//! Adapt gateway candidates to the pure pool scheduler and apply its decisions.

use super::config::{normalized_presets, pool_config_for_candidate, pool_sort_seed};
use super::probes::should_enforce_active_probe_sealed_pool;
use super::{
    PoolCatalogKeyContext, PoolSchedulerApplyOutcome, POOL_ACTIVE_PROBE_SEALED_SKIP_REASON,
};
use crate::execution::orchestration::LocalExecutionCandidateMetadata;
use crate::execution::serving::{EligibleLocalExecutionCandidate, SkippedLocalExecutionCandidate};
use aether_scheduling_pool::{
    run_pool_scheduler_with_runtime, PoolCandidateFacts, PoolCandidateInput,
    PoolCandidateOrchestration, POOL_ACCOUNT_BLOCKED_SKIP_REASON,
    POOL_ACCOUNT_EXHAUSTED_SKIP_REASON, POOL_COOLDOWN_SKIP_REASON,
    POOL_COST_LIMIT_REACHED_SKIP_REASON,
};
use aether_scheduling_runtime::{ProviderPoolConfig, ProviderPoolRuntimeState};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn apply_local_execution_pool_scheduler_with_runtime_map(
    candidates: Vec<EligibleLocalExecutionCandidate>,
    runtime_by_provider: &BTreeMap<String, ProviderPoolRuntimeState>,
    key_context_by_id: &BTreeMap<String, PoolCatalogKeyContext>,
) -> (
    Vec<EligibleLocalExecutionCandidate>,
    Vec<SkippedLocalExecutionCandidate>,
) {
    let outcome = apply_local_execution_pool_scheduler_with_runtime_map_outcome(
        candidates,
        runtime_by_provider,
        key_context_by_id,
    );
    (outcome.candidates, outcome.skipped)
}

pub(super) fn apply_local_execution_pool_scheduler_with_runtime_map_outcome(
    candidates: Vec<EligibleLocalExecutionCandidate>,
    runtime_by_provider: &BTreeMap<String, ProviderPoolRuntimeState>,
    key_context_by_id: &BTreeMap<String, PoolCatalogKeyContext>,
) -> PoolSchedulerApplyOutcome {
    apply_local_execution_pool_scheduler_with_runtime_map_outcome_and_configs(
        candidates,
        runtime_by_provider,
        key_context_by_id,
        &BTreeMap::new(),
    )
}

pub(super) fn apply_local_execution_pool_scheduler_with_runtime_map_outcome_and_configs(
    candidates: Vec<EligibleLocalExecutionCandidate>,
    runtime_by_provider: &BTreeMap<String, ProviderPoolRuntimeState>,
    key_context_by_id: &BTreeMap<String, PoolCatalogKeyContext>,
    effective_pool_config_by_provider: &BTreeMap<String, ProviderPoolConfig>,
) -> PoolSchedulerApplyOutcome {
    // The second pass only runs if an active probe set sealed a candidate.
    // Off-page members count too. Ordinary requests can move the page directly.
    let retry_page = runtime_by_provider
        .values()
        .any(|runtime| runtime.active_probe_count() > 0)
        .then(|| candidates.clone());
    let (scheduled, skipped) = run_local_execution_pool_scheduler_with_runtime_map(
        candidates,
        runtime_by_provider,
        key_context_by_id,
        effective_pool_config_by_provider,
        retry_page.is_some(),
    );
    let mut active_probe_evicted_members_by_provider =
        active_probe_evicted_members_from_skipped(&skipped, runtime_by_provider);
    let active_probe_seal_fallback_provider_ids = if scheduled.is_empty() {
        skipped
            .iter()
            .filter(|skipped| skipped.skip_reason == POOL_ACTIVE_PROBE_SEALED_SKIP_REASON)
            .map(|skipped| skipped.candidate.provider_id.clone())
            .collect::<BTreeSet<_>>()
    } else {
        BTreeSet::new()
    };

    let Some(candidates) =
        retry_page.filter(|_| !active_probe_seal_fallback_provider_ids.is_empty())
    else {
        return PoolSchedulerApplyOutcome {
            candidates: scheduled,
            skipped,
            active_probe_seal_fallback_provider_ids,
            active_probe_evicted_members_by_provider,
        };
    };

    let (scheduled, skipped) = run_local_execution_pool_scheduler_with_runtime_map(
        candidates,
        runtime_by_provider,
        key_context_by_id,
        effective_pool_config_by_provider,
        false,
    );
    merge_active_probe_evictions(
        &mut active_probe_evicted_members_by_provider,
        active_probe_evicted_members_from_skipped(&skipped, runtime_by_provider),
    );
    PoolSchedulerApplyOutcome {
        candidates: scheduled,
        skipped,
        active_probe_seal_fallback_provider_ids,
        active_probe_evicted_members_by_provider,
    }
}

fn merge_active_probe_evictions(
    target: &mut BTreeMap<String, BTreeSet<String>>,
    source: BTreeMap<String, BTreeSet<String>>,
) {
    for (provider_id, key_ids) in source {
        target.entry(provider_id).or_default().extend(key_ids);
    }
}

fn active_probe_evicted_members_from_skipped(
    skipped: &[SkippedLocalExecutionCandidate],
    runtime_by_provider: &BTreeMap<String, ProviderPoolRuntimeState>,
) -> BTreeMap<String, BTreeSet<String>> {
    if skipped.is_empty() {
        return BTreeMap::new();
    }

    let mut evicted = BTreeMap::<String, BTreeSet<String>>::new();
    for skipped_candidate in skipped {
        if !matches!(
            skipped_candidate.skip_reason,
            POOL_ACCOUNT_BLOCKED_SKIP_REASON
                | POOL_ACCOUNT_EXHAUSTED_SKIP_REASON
                | POOL_COOLDOWN_SKIP_REASON
                | POOL_COST_LIMIT_REACHED_SKIP_REASON
        ) {
            continue;
        }
        let Some(runtime) = runtime_by_provider.get(&skipped_candidate.candidate.provider_id)
        else {
            continue;
        };
        if runtime
            .active_probe_member_ids
            .contains(&skipped_candidate.candidate.key_id)
        {
            evicted
                .entry(skipped_candidate.candidate.provider_id.clone())
                .or_default()
                .insert(skipped_candidate.candidate.key_id.clone());
        }
    }
    evicted
}

fn run_local_execution_pool_scheduler_with_runtime_map(
    candidates: Vec<EligibleLocalExecutionCandidate>,
    runtime_by_provider: &BTreeMap<String, ProviderPoolRuntimeState>,
    key_context_by_id: &BTreeMap<String, PoolCatalogKeyContext>,
    effective_pool_config_by_provider: &BTreeMap<String, ProviderPoolConfig>,
    enforce_active_probe_seal: bool,
) -> (
    Vec<EligibleLocalExecutionCandidate>,
    Vec<SkippedLocalExecutionCandidate>,
) {
    // Only group overrides are uniform. Without one, each transport can carry
    // its own policy even when its provider ID matches the previous candidate.
    let mut page_configs = BTreeMap::new();
    let mut inputs = Vec::with_capacity(candidates.len());
    let mut skipped_candidates = Vec::new();
    for candidate in candidates {
        let key_context = key_context_by_id
            .get(&candidate.candidate.key_id)
            .cloned()
            .unwrap_or_else(|| {
                // An explicitly non-empty metadata snapshot should contain
                // every catalog key in this page. If one disappeared between
                // reads, fail closed for that key instead of sending traffic
                // with an unknown quota state. Empty maps are retained for
                // callers/tests that intentionally provide no runtime context.
                if key_context_by_id.is_empty() {
                    PoolCatalogKeyContext::default()
                } else {
                    PoolCatalogKeyContext {
                        quota_hard_blocked: true,
                        ..PoolCatalogKeyContext::default()
                    }
                }
            });
        let provider_id = &candidate.candidate.provider_id;
        let provider_type = &candidate.transport.provider.provider_type;
        let effective = effective_pool_config_by_provider.get(provider_id);
        let local = if effective.is_none() {
            pool_config_for_candidate(&candidate)
        } else {
            None
        };
        let config = effective.or(local.as_ref());
        if enforce_active_probe_seal
            && config.is_some_and(should_enforce_active_probe_sealed_pool)
            && runtime_by_provider.get(provider_id).is_some_and(|runtime| {
                runtime.active_probe_count() > 0
                    && !runtime
                        .active_probe_member_ids
                        .contains(&candidate.candidate.key_id)
            })
        {
            skipped_candidates.push(SkippedLocalExecutionCandidate {
                candidate: candidate.candidate,
                skip_reason: POOL_ACTIVE_PROBE_SEALED_SKIP_REASON,
                transport: Some(candidate.transport),
                ranking: candidate.ranking,
                extra_data: None,
            });
            continue;
        }

        let pool_config = match effective {
            Some(config) => Some(
                page_configs
                    .entry((provider_id.clone(), provider_type.clone()))
                    .or_insert_with(|| {
                        config.scheduling_config(normalized_presets(config, provider_type))
                    })
                    .clone(),
            ),
            None => local
                .as_ref()
                .map(|config| config.scheduling_config(normalized_presets(config, provider_type))),
        };
        inputs.push(PoolCandidateInput {
            facts: pool_candidate_facts(&candidate),
            pool_config,
            key_context,
            candidate,
        });
    }
    let outcome = run_pool_scheduler_with_runtime(
        inputs,
        |id| runtime_by_provider.get(id).map(|state| &state.scheduling),
        pool_sort_seed().as_str(),
    );

    let candidates = outcome
        .candidates
        .into_iter()
        .map(|scheduled| apply_pool_orchestration(scheduled.candidate, scheduled.orchestration))
        .collect::<Vec<_>>();
    skipped_candidates.extend(outcome.skipped_candidates.into_iter().map(|skipped| {
        SkippedLocalExecutionCandidate {
            candidate: skipped.candidate.candidate,
            skip_reason: skipped.skip_reason,
            transport: Some(skipped.candidate.transport),
            ranking: skipped.candidate.ranking,
            extra_data: None,
        }
    }));

    (candidates, skipped_candidates)
}

fn pool_candidate_facts(candidate: &EligibleLocalExecutionCandidate) -> PoolCandidateFacts {
    PoolCandidateFacts {
        provider_id: candidate.candidate.provider_id.clone(),
        endpoint_id: candidate.candidate.endpoint_id.clone(),
        model_id: candidate.candidate.model_id.clone(),
        selected_provider_model_name: candidate.candidate.selected_provider_model_name.clone(),
        provider_api_format: candidate.provider_api_format.clone(),
        key_id: candidate.candidate.key_id.clone(),
        key_internal_priority: candidate.candidate.key_internal_priority,
    }
}

pub(super) fn pool_cursor_candidate_group_id(group: &EligibleLocalExecutionCandidate) -> String {
    format!(
        "provider={}|endpoint={}|model={}|selected_model={}|api_format={}|singleton_key=*",
        group.candidate.provider_id,
        group.candidate.endpoint_id,
        group.candidate.model_id,
        group.candidate.selected_provider_model_name,
        group.provider_api_format,
    )
}

fn apply_pool_orchestration(
    mut candidate: EligibleLocalExecutionCandidate,
    orchestration: PoolCandidateOrchestration,
) -> EligibleLocalExecutionCandidate {
    let scheduler_affinity_epoch = candidate.orchestration.scheduler_affinity_epoch;
    let sticky_key_attempts = candidate.orchestration.sticky_key_attempts;
    candidate.orchestration = LocalExecutionCandidateMetadata {
        candidate_group_id: orchestration.candidate_group_id,
        pool_key_index: orchestration.pool_key_index,
        pool_key_lease: None,
        scheduler_affinity_epoch,
        sticky_key_attempts,
    };
    candidate
}
