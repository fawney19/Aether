//! Admit candidates in page order, then read and validate transport snapshots.

use super::{PoolKeyCursor, ROUTING_PROFILE_DISALLOWED_KEY_SKIP_REASON};
use crate::execution::orchestration::LocalExecutionCandidateMetadata;
use crate::execution::serving::{
    candidate_auth_channel_skip_reason, candidate_common_transport_skip_reason,
    read_candidate_transport_snapshot_arc, CandidateTransportPolicyFacts,
    EligibleLocalExecutionCandidate, GatewayProviderTransportSnapshot, LocalExecutionCandidateKind,
    PlannerAppState, SkippedLocalExecutionCandidate,
};
use crate::observability::stage_metrics::observe_gateway_stage_ms;
use aether_data_contracts::repository::candidate_selection::StoredMinimalCandidateSelectionRow;
use aether_data_contracts::repository::provider_catalog::StoredProviderCatalogKey;
use aether_scheduling_pool::POOL_ACCOUNT_EXHAUSTED_SKIP_REASON;
use aether_scheduling_runtime::provider_pool_cache_affinity_enabled;
use aether_scheduling_runtime::state::read_provider_pool_sticky_bound_key_id;
use std::sync::Arc;
use tracing::warn;

use aether_scheduling_selection::SchedulerMinimalCandidateSelectionCandidate as PoolCandidate;
use futures_util::{stream, StreamExt};

// Limit outstanding cache misses per request. Buffered futures preserve input
// order even when later snapshots are already hot. Dropping the page cancels
// the remaining lookups without leaving detached tasks behind.
pub(super) const SNAPSHOT_CONCURRENCY: usize = 4;

impl PoolKeyCursor<'_> {
    pub(super) async fn sticky_candidate(&mut self) -> Option<EligibleLocalExecutionCandidate> {
        let pool_config = self.effective_pool_config.as_ref()?.clone();
        if !provider_pool_cache_affinity_enabled(&pool_config) {
            return None;
        }
        let sticky_key_id = read_provider_pool_sticky_bound_key_id(
            self.state.app().runtime_state.as_ref(),
            self.group.candidate.provider_id.as_str(),
            &pool_config,
            self.sticky_session_token.as_deref(),
        )
        .await?;
        if !self.key_allowed(&sticky_key_id) {
            return None;
        }
        if self.seen_key_ids.contains(&sticky_key_id) {
            return None;
        }

        let key = match self
            .state
            .app()
            .read_provider_catalog_keys_by_ids(std::slice::from_ref(&sticky_key_id))
            .await
        {
            Ok(mut keys) => keys.pop()?,
            Err(err) => {
                warn!(
                    event_name = "pool_group_sticky_key_load_failed",
                    log_type = "event",
                    provider_id = %self.group.candidate.provider_id,
                    endpoint_id = %self.group.candidate.endpoint_id,
                    model_id = %self.group.candidate.model_id,
                    key_id = %sticky_key_id,
                    error = ?err,
                    "gateway pool scheduler failed to read sticky pool key"
                );
                return None;
            }
        };
        if key.provider_id != self.group.candidate.provider_id {
            return None;
        }

        if pool_config.reserve_minimum_quota
            && aether_provider_pool::provider_pool_key_minimum_quota_reached(
                &key,
                self.group.candidate.provider_type.as_str(),
                Some(self.group.candidate.selected_provider_model_name.as_str()),
            )
        {
            self.seen_key_ids.insert(key.id.clone());
            self.record_skip_reason(POOL_ACCOUNT_EXHAUSTED_SKIP_REASON);
            self.skipped_candidates
                .push(SkippedLocalExecutionCandidate {
                    candidate: pool_candidate_from_catalog_key(&self.group, key),
                    skip_reason: POOL_ACCOUNT_EXHAUSTED_SKIP_REASON,
                    transport: None,
                    ranking: self.group.ranking.clone(),
                    extra_data: None,
                });
            return None;
        }

        let candidate = pool_candidate_from_catalog_key(&self.group, key);
        if !self.admit_candidate(&candidate) {
            return None;
        }
        let (candidate, transport) = load_transport(self.state, candidate).await;
        self.validate_candidate(candidate, transport)
    }

    pub(super) async fn build_page_eligible_candidates(
        &mut self,
        rows: Vec<StoredMinimalCandidateSelectionRow>,
    ) -> Vec<EligibleLocalExecutionCandidate> {
        let materialized = rows.len();
        let mut admitted = Vec::with_capacity(materialized);
        for row in rows {
            let candidate = pool_candidate_from_row(&self.group, row);
            if self.admit_candidate(&candidate) {
                admitted.push(candidate);
            }
        }
        self.scan.record_page(materialized, admitted.len());

        let ids = admitted
            .iter()
            .map(|candidate| candidate.key_id.clone())
            .collect();
        crate::data::GatewayDataState::with_pool_catalog_page(ids, self.resolve_page(admitted))
            .await
    }

    async fn resolve_page(
        &mut self,
        admitted: Vec<PoolCandidate>,
    ) -> Vec<EligibleLocalExecutionCandidate> {
        let started_at = std::time::Instant::now();
        let state = self.state;
        let mut candidates = Vec::with_capacity(admitted.len());
        let mut snapshots =
            ordered_snapshots(admitted, move |candidate| load_transport(state, candidate));
        while let Some((candidate, transport)) = snapshots.next().await {
            if let Some(candidate) = self.validate_candidate(candidate, transport) {
                candidates.push(candidate);
            }
        }
        observe_gateway_stage_ms("pool_resolve_page", started_at.elapsed().as_millis() as u64);
        candidates
    }

    fn admit_candidate(&mut self, candidate: &PoolCandidate) -> bool {
        if !self.key_allowed(&candidate.key_id) {
            self.record_skip_reason(ROUTING_PROFILE_DISALLOWED_KEY_SKIP_REASON);
            return false;
        }
        self.seen_key_ids.insert(candidate.key_id.clone())
    }

    fn validate_candidate(
        &mut self,
        candidate: PoolCandidate,
        transport: Option<Arc<GatewayProviderTransportSnapshot>>,
    ) -> Option<EligibleLocalExecutionCandidate> {
        let Some(transport) = transport else {
            self.record_skip_reason("transport_snapshot_missing");
            return None;
        };
        if let Some(skip_reason) =
            candidate_auth_channel_skip_reason(&transport, self.request_auth_channel.as_deref())
        {
            self.record_skip_reason(skip_reason);
            return None;
        }
        if let Some(skip_reason) = candidate_common_transport_skip_reason(
            &transport,
            pool_candidate_transport_policy_facts(&candidate),
            self.requested_model.as_deref(),
        ) {
            self.record_skip_reason(skip_reason);
            return None;
        }
        Some(EligibleLocalExecutionCandidate {
            kind: LocalExecutionCandidateKind::SingleKey,
            candidate,
            provider_api_format: transport.endpoint.api_format.trim().to_ascii_lowercase(),
            transport,
            orchestration: LocalExecutionCandidateMetadata::default(),
            ranking: self.group.ranking.clone(),
        })
    }
}

pub(super) fn ordered_snapshots<T, F, Fut>(
    items: Vec<T>,
    load: F,
) -> impl futures_util::Stream<Item = Fut::Output> + Unpin
where
    F: FnMut(T) -> Fut + Unpin,
    Fut: std::future::Future,
    T: Unpin,
{
    stream::iter(items).map(load).buffered(SNAPSHOT_CONCURRENCY)
}

async fn load_transport(
    state: PlannerAppState<'_>,
    candidate: PoolCandidate,
) -> (PoolCandidate, Option<Arc<GatewayProviderTransportSnapshot>>) {
    let started_at = std::time::Instant::now();
    let transport = read_candidate_transport_snapshot_arc(state, &candidate).await;
    observe_gateway_stage_ms(
        "candidate_transport_snapshot",
        started_at.elapsed().as_millis() as u64,
    );
    (candidate, transport)
}

fn pool_candidate_transport_policy_facts(
    candidate: &PoolCandidate,
) -> CandidateTransportPolicyFacts<'_> {
    CandidateTransportPolicyFacts {
        endpoint_api_format: candidate.endpoint_api_format.as_str(),
        global_model_name: candidate.global_model_name.as_str(),
        selected_provider_model_name: candidate.selected_provider_model_name.as_str(),
        mapping_matched_model: candidate.mapping_matched_model.as_deref(),
    }
}

fn pool_candidate_from_row(
    group: &EligibleLocalExecutionCandidate,
    row: StoredMinimalCandidateSelectionRow,
) -> PoolCandidate {
    let mut candidate = group.candidate.clone();
    candidate.key_id = row.key_id;
    candidate.key_name = row.key_name;
    candidate.key_auth_type = row.key_auth_type;
    candidate.key_internal_priority = row.key_internal_priority;
    candidate.key_global_priority_for_format =
        aether_scheduling_selection::extract_global_priority_for_format(
            row.key_global_priority_by_format.as_ref(),
            group.candidate.endpoint_api_format.as_str(),
        )
        .ok()
        .flatten();
    candidate.key_capabilities = row.key_capabilities;
    candidate
}

fn pool_candidate_from_catalog_key(
    group: &EligibleLocalExecutionCandidate,
    key: StoredProviderCatalogKey,
) -> PoolCandidate {
    let mut candidate = group.candidate.clone();
    candidate.key_id = key.id;
    candidate.key_name = key.name;
    candidate.key_auth_type = key.auth_type;
    candidate.key_internal_priority = key.internal_priority;
    candidate.key_global_priority_for_format =
        aether_scheduling_selection::extract_global_priority_for_format(
            key.global_priority_by_format.as_ref(),
            group.candidate.endpoint_api_format.as_str(),
        )
        .ok()
        .flatten();
    candidate.key_capabilities = key.capabilities;
    candidate
}
