//! Request-scoped pool dispatch. The cursor coordinates pages and hands out a
//! bounded window. Ranking policy lives in aether-scheduling-pool and scan limits
//! live in aether-scheduling-dispatch.
mod catalog;
mod config;
mod diagnostics;
mod eligibility;
mod pages;
mod probes;
mod ranking;
mod scores;
#[cfg(test)]
mod tests;

use crate::background::maintenance::spawn_pool_quota_probe_replenish_for_request;
use crate::execution::serving::{
    EligibleLocalExecutionCandidate, LocalExecutionCandidateKind, PlannerAppState,
    SkippedLocalExecutionCandidate,
};
use crate::observability::stage_metrics::observe_gateway_stage_ms;
use aether_data_contracts::repository::candidate_selection::{
    StoredMinimalCandidateSelectionRow, StoredPoolKeyCandidateOrder,
};
use aether_scheduling_pool::PoolMemberSignals;
use aether_scheduling_routing::ResolvedRoutingPolicy;
use aether_scheduling_runtime::state::read_provider_pool_key_cooldown_reason;
use aether_scheduling_runtime::state::read_provider_pool_scheduling_runtime_state;
use aether_scheduling_runtime::{ProviderPoolConfig, ProviderPoolRuntimeState};
use catalog::read_pool_catalog_key_contexts_by_id;
use config::{
    effective_pool_config_for_group, pool_config_for_candidate, pool_key_candidate_order_for_group,
};
use probes::{
    prune_unschedulable_active_probe_members_for_request,
    should_trigger_active_probe_burst_for_request, spawn_active_probe_member_evictions_for_request,
};
use ranking::{
    apply_local_execution_pool_scheduler_with_runtime_map_outcome_and_configs,
    pool_cursor_candidate_group_id,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use tracing::warn;

const POOL_ACTIVE_PROBE_SEALED_SKIP_REASON: &str = "pool_active_probe_sealed";
const ROUTING_PROFILE_DISALLOWED_KEY_SKIP_REASON: &str = "routing_profile_disallowed_key";

type PoolCatalogKeyContext = PoolMemberSignals;

pub(crate) async fn apply_local_execution_pool_scheduler(
    state: PlannerAppState<'_>,
    candidates: Vec<EligibleLocalExecutionCandidate>,
    sticky_session_token: Option<&str>,
    requested_model: Option<&str>,
    request_auth_channel: Option<&str>,
) -> (
    Vec<EligibleLocalExecutionCandidate>,
    Vec<SkippedLocalExecutionCandidate>,
) {
    if candidates.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let sticky_session_token = sticky_session_token
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let mut scheduled = Vec::new();
    let mut skipped = Vec::new();
    for candidate in candidates {
        if candidate.kind == LocalExecutionCandidateKind::PoolGroup {
            let mut expanded = expand_pool_group_candidate(
                state,
                candidate,
                sticky_session_token,
                requested_model,
                request_auth_channel,
            )
            .await;
            scheduled.append(&mut expanded.0);
            skipped.append(&mut expanded.1);
        } else {
            scheduled.push(candidate);
        }
    }

    (scheduled, skipped)
}

async fn schedule_pool_page_candidates(
    state: PlannerAppState<'_>,
    candidates: Vec<EligibleLocalExecutionCandidate>,
    sticky_session_token: Option<&str>,
    effective_pool_config: Option<&ProviderPoolConfig>,
    provider_model_name: Option<&str>,
) -> (
    Vec<EligibleLocalExecutionCandidate>,
    Vec<SkippedLocalExecutionCandidate>,
) {
    if candidates.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let (key_context_by_id, (mut runtime_by_provider, pool_config_by_provider)) = tokio::join!(
        read_pool_catalog_key_contexts_by_id(
            state,
            &candidates,
            provider_model_name,
            effective_pool_config,
        ),
        read_page_runtime(
            state,
            &candidates,
            effective_pool_config,
            sticky_session_token
        ),
    );
    let mut burst_provider_ids = BTreeSet::<String>::new();
    let preflight_evictions = prune_unschedulable_active_probe_members_for_request(
        &mut runtime_by_provider,
        &candidates,
        &key_context_by_id,
    );
    spawn_active_probe_member_evictions_for_request(state, &preflight_evictions);
    burst_provider_ids.extend(preflight_evictions.keys().cloned());

    for (provider_id, pool_config) in &pool_config_by_provider {
        let Some(runtime) = runtime_by_provider.get(provider_id) else {
            continue;
        };
        if should_trigger_active_probe_burst_for_request(pool_config, runtime) {
            burst_provider_ids.insert(provider_id.clone());
        }
    }

    let effective_pool_config_by_provider = effective_pool_config
        .map(|config| {
            BTreeMap::from([(candidates[0].candidate.provider_id.clone(), config.clone())])
        })
        .unwrap_or_default();
    let rank_started_at = std::time::Instant::now();
    let outcome = apply_local_execution_pool_scheduler_with_runtime_map_outcome_and_configs(
        candidates,
        &runtime_by_provider,
        &key_context_by_id,
        &effective_pool_config_by_provider,
    );
    observe_gateway_stage_ms(
        "pool_rank_page",
        rank_started_at.elapsed().as_millis() as u64,
    );
    let scheduled = outcome.candidates;
    let skipped = outcome.skipped;
    burst_provider_ids.extend(outcome.active_probe_seal_fallback_provider_ids);
    spawn_active_probe_member_evictions_for_request(
        state,
        &outcome.active_probe_evicted_members_by_provider,
    );
    burst_provider_ids.extend(
        outcome
            .active_probe_evicted_members_by_provider
            .keys()
            .cloned(),
    );

    for skipped_candidate in &skipped {
        if skipped_candidate.skip_reason == POOL_ACTIVE_PROBE_SEALED_SKIP_REASON {
            burst_provider_ids.insert(skipped_candidate.candidate.provider_id.clone());
        }
    }

    for provider_id in burst_provider_ids {
        let _ = spawn_pool_quota_probe_replenish_for_request(state.app().clone(), provider_id);
    }

    (scheduled, skipped)
}

async fn read_page_runtime(
    state: PlannerAppState<'_>,
    candidates: &[EligibleLocalExecutionCandidate],
    effective_pool_config: Option<&ProviderPoolConfig>,
    sticky_session_token: Option<&str>,
) -> (
    BTreeMap<String, ProviderPoolRuntimeState>,
    BTreeMap<String, ProviderPoolConfig>,
) {
    let mut provider_runtime_requirements =
        BTreeMap::<String, (ProviderPoolConfig, BTreeSet<String>)>::new();
    for candidate in candidates {
        let Some(pool_config) = effective_pool_config
            .map(std::borrow::Cow::Borrowed)
            .or_else(|| pool_config_for_candidate(candidate).map(std::borrow::Cow::Owned))
        else {
            continue;
        };
        let entry = provider_runtime_requirements
            .entry(candidate.candidate.provider_id.clone())
            .or_insert_with(|| (pool_config.into_owned(), BTreeSet::new()));
        entry.1.insert(candidate.candidate.key_id.clone());
    }

    let mut runtime_by_provider = BTreeMap::new();
    let mut pool_config_by_provider = BTreeMap::new();
    for (provider_id, (pool_config, key_ids)) in provider_runtime_requirements {
        let key_ids = key_ids.into_iter().collect::<Vec<_>>();
        let runtime = if key_ids.is_empty() {
            ProviderPoolRuntimeState::default()
        } else {
            let runtime_started_at = std::time::Instant::now();
            let runtime = read_provider_pool_scheduling_runtime_state(
                state.app().runtime_state.as_ref(),
                provider_id.as_str(),
                &key_ids,
                &pool_config,
                sticky_session_token,
            )
            .await;
            observe_gateway_stage_ms(
                "pool_runtime_state",
                runtime_started_at.elapsed().as_millis() as u64,
            );
            runtime
        };
        pool_config_by_provider.insert(provider_id.clone(), pool_config);
        runtime_by_provider.insert(provider_id, runtime);
    }

    (runtime_by_provider, pool_config_by_provider)
}

async fn expand_pool_group_candidate(
    state: PlannerAppState<'_>,
    group: EligibleLocalExecutionCandidate,
    sticky_session_token: Option<&str>,
    requested_model: Option<&str>,
    request_auth_channel: Option<&str>,
) -> (
    Vec<EligibleLocalExecutionCandidate>,
    Vec<SkippedLocalExecutionCandidate>,
) {
    let mut cursor = PoolKeyCursor::new(
        state,
        group,
        sticky_session_token,
        requested_model,
        request_auth_channel,
    );
    let mut scheduled = Vec::new();
    let mut skipped = Vec::new();

    while let Some(candidate) = cursor.next_key().await {
        scheduled.push(candidate);
    }
    skipped.append(&mut cursor.take_skipped_candidates());

    if scheduled.is_empty() {
        cursor.log_exhausted();
    }
    (scheduled, skipped)
}

pub(crate) struct PoolKeyCursor<'a> {
    state: PlannerAppState<'a>,
    group: EligibleLocalExecutionCandidate,
    sticky_session_token: Option<String>,
    requested_model: Option<String>,
    request_auth_channel: Option<String>,
    routing_keys: Option<pages::RoutingKeys>,
    effective_pool_config: Option<ProviderPoolConfig>,
    runtime_miss_trace_id: Option<String>,
    record_runtime_miss_diagnostic: bool,
    pool_key_order: StoredPoolKeyCandidateOrder,
    next_offset: u32,
    scan: aether_scheduling_dispatch::PoolScanBudget,
    score_top_n: u32,
    score_next_offset: u32,
    score_phase_exhausted: bool,
    score_schedule_interest_count: usize,
    routing_allowed_key_offset: usize,
    routing_allowed_rows: Option<VecDeque<StoredMinimalCandidateSelectionRow>>,
    skip_reason_counts: BTreeMap<&'static str, u32>,
    next_pool_key_index: u32,
    sticky_candidate_loaded: bool,
    seen_key_ids: BTreeSet<String>,
    queued_candidates: VecDeque<EligibleLocalExecutionCandidate>,
    skipped_candidates: Vec<SkippedLocalExecutionCandidate>,
    exhausted_logged: bool,
    returned_key_count: u32,
    exhaustion_skip_recorded: bool,
}

impl<'a> PoolKeyCursor<'a> {
    pub(crate) fn provider_id(&self) -> &str {
        self.group.candidate.provider_id.as_str()
    }

    pub(crate) fn endpoint_id(&self) -> &str {
        self.group.candidate.endpoint_id.as_str()
    }

    pub(crate) fn new(
        state: PlannerAppState<'a>,
        group: EligibleLocalExecutionCandidate,
        sticky_session_token: Option<&str>,
        requested_model: Option<&str>,
        request_auth_channel: Option<&str>,
    ) -> Self {
        Self::new_with_routing_policy(
            state,
            group,
            sticky_session_token,
            requested_model,
            request_auth_channel,
            None,
        )
    }

    pub(crate) fn new_with_routing_policy(
        state: PlannerAppState<'a>,
        group: EligibleLocalExecutionCandidate,
        sticky_session_token: Option<&str>,
        requested_model: Option<&str>,
        request_auth_channel: Option<&str>,
        routing_policy: Option<&ResolvedRoutingPolicy>,
    ) -> Self {
        let effective_pool_config = effective_pool_config_for_group(&group, routing_policy);
        let pool_key_order =
            pool_key_candidate_order_for_group(&group, effective_pool_config.as_ref());
        let routing_keys = routing_policy.and_then(|policy| {
            pages::RoutingKeys::new(
                &policy.ranking_overlay,
                &group.candidate.endpoint_api_format,
            )
        });
        let score_top_n = effective_pool_config
            .as_ref()
            .map(|config| config.score_top_n)
            .unwrap_or(u64::from(
                aether_scheduling_dispatch::DEFAULT_POOL_PAGE_SIZE,
            ))
            .clamp(1, u64::from(u32::MAX)) as u32;
        let configured_max_scanned_keys = effective_pool_config
            .as_ref()
            .map(|config| config.score_fallback_scan_limit)
            .unwrap_or(u64::from(aether_scheduling_dispatch::DEFAULT_POOL_MAX_SCAN));
        let scan = aether_scheduling_dispatch::PoolScanBudget::new(
            aether_scheduling_dispatch::PoolWindowConfig::default(),
            configured_max_scanned_keys,
        );
        Self {
            state,
            group,
            sticky_session_token: sticky_session_token.map(str::to_string),
            requested_model: requested_model.map(str::to_string),
            request_auth_channel: request_auth_channel.map(str::to_string),
            routing_keys,
            effective_pool_config,
            runtime_miss_trace_id: None,
            record_runtime_miss_diagnostic: false,
            pool_key_order,
            next_offset: 0,
            scan,
            score_top_n,
            score_next_offset: 0,
            score_phase_exhausted: false,
            score_schedule_interest_count: 0,
            routing_allowed_key_offset: 0,
            routing_allowed_rows: None,
            skip_reason_counts: BTreeMap::new(),
            next_pool_key_index: 0,
            sticky_candidate_loaded: false,
            seen_key_ids: BTreeSet::new(),
            queued_candidates: VecDeque::new(),
            skipped_candidates: Vec::new(),
            exhausted_logged: false,
            returned_key_count: 0,
            exhaustion_skip_recorded: false,
        }
    }

    pub(crate) fn with_runtime_miss_diagnostic(
        mut self,
        trace_id: &str,
        record_runtime_miss_diagnostic: bool,
    ) -> Self {
        if record_runtime_miss_diagnostic {
            self.runtime_miss_trace_id = Some(trace_id.to_string());
            self.record_runtime_miss_diagnostic = true;
        }
        self
    }

    pub(crate) async fn next_key(&mut self) -> Option<EligibleLocalExecutionCandidate> {
        let started_at = std::time::Instant::now();
        let result = loop {
            if let Some(candidate) = self.next_queued_candidate().await {
                self.returned_key_count = self.returned_key_count.saturating_add(1);
                break Some(candidate);
            }

            if !self.sticky_candidate_loaded {
                self.sticky_candidate_loaded = true;
                if let Some(candidate) = self.sticky_candidate().await {
                    self.queued_candidates.push_back(candidate);
                    continue;
                }
            }

            if !self.refill_queued_candidates().await {
                break None;
            }
        };
        observe_gateway_stage_ms(
            "pool_cursor_next_key",
            started_at.elapsed().as_millis() as u64,
        );
        result
    }

    async fn refill_queued_candidates(&mut self) -> bool {
        let refill_target = self.scan.window().window_size.max(1) as usize;

        loop {
            let mut candidates = Vec::new();
            // Keep pool expansion bounded; the cursor freezes one small window at a time.
            while candidates.len() < refill_target {
                let Some(mut page_candidates) = self.next_page_candidates().await else {
                    break;
                };
                candidates.append(&mut page_candidates);
            }

            if candidates.is_empty() {
                return false;
            }

            let (mut scheduled, mut skipped) = schedule_pool_page_candidates(
                self.state,
                candidates,
                self.sticky_session_token.as_deref(),
                self.effective_pool_config.as_ref(),
                Some(self.group.candidate.selected_provider_model_name.as_str()),
            )
            .await;
            self.record_skipped_candidates(&skipped);
            self.skipped_candidates.append(&mut skipped);

            if scheduled.is_empty() {
                continue;
            }

            scheduled.truncate(refill_target);
            self.queued_candidates.extend(scheduled.drain(..));
            return true;
        }
    }

    async fn next_queued_candidate(&mut self) -> Option<EligibleLocalExecutionCandidate> {
        while let Some(candidate) = self.queued_candidates.pop_front() {
            let mut candidate = candidate;
            if self.skip_candidate_if_routing_profile_disallowed(&candidate) {
                continue;
            }
            if self.skip_candidate_if_runtime_cooldown(&candidate).await {
                continue;
            }
            if candidate.orchestration.candidate_group_id.is_none() {
                candidate.orchestration.candidate_group_id =
                    Some(pool_cursor_candidate_group_id(&self.group));
            }
            candidate.orchestration.pool_key_index = Some(self.next_pool_key_index);
            self.next_pool_key_index = self.next_pool_key_index.saturating_add(1);
            return Some(candidate);
        }

        None
    }

    fn skip_candidate_if_routing_profile_disallowed(
        &mut self,
        candidate: &EligibleLocalExecutionCandidate,
    ) -> bool {
        if self.key_allowed(&candidate.candidate.key_id) {
            return false;
        }
        self.record_skip_reason(ROUTING_PROFILE_DISALLOWED_KEY_SKIP_REASON);
        self.skipped_candidates
            .push(SkippedLocalExecutionCandidate {
                candidate: candidate.candidate.clone(),
                skip_reason: ROUTING_PROFILE_DISALLOWED_KEY_SKIP_REASON,
                transport: Some(candidate.transport.clone()),
                ranking: candidate.ranking.clone(),
                extra_data: None,
            });
        true
    }

    async fn skip_candidate_if_runtime_cooldown(
        &mut self,
        candidate: &EligibleLocalExecutionCandidate,
    ) -> bool {
        match read_provider_pool_key_cooldown_reason(
            self.state.app().runtime_state.as_ref(),
            candidate.candidate.provider_id.as_str(),
            candidate.candidate.key_id.as_str(),
        )
        .await
        {
            Ok(Some(_)) => {
                self.record_skip_reason("pool_cooldown");
                self.skipped_candidates
                    .push(SkippedLocalExecutionCandidate {
                        candidate: candidate.candidate.clone(),
                        skip_reason: "pool_cooldown",
                        transport: Some(candidate.transport.clone()),
                        ranking: candidate.ranking.clone(),
                        extra_data: None,
                    });
                self.spawn_active_probe_member_eviction_and_replenish(candidate);
                true
            }
            Ok(None) => false,
            Err(err) => {
                warn!(
                    event_name = "pool_key_cooldown_check_failed",
                    log_type = "event",
                    provider_id = %candidate.candidate.provider_id,
                    endpoint_id = %candidate.candidate.endpoint_id,
                    model_id = %candidate.candidate.model_id,
                    key_id = %candidate.candidate.key_id,
                    error = ?err,
                    "gateway pool scheduler failed to read pool key cooldown; scheduling key"
                );
                false
            }
        }
    }
}

struct PoolSchedulerApplyOutcome {
    candidates: Vec<EligibleLocalExecutionCandidate>,
    skipped: Vec<SkippedLocalExecutionCandidate>,
    active_probe_seal_fallback_provider_ids: BTreeSet<String>,
    active_probe_evicted_members_by_provider: BTreeMap<String, BTreeSet<String>>,
}
