//! Fallback pages and explicitly allowed routing keys.

use super::PoolKeyCursor;
use crate::execution::serving::EligibleLocalExecutionCandidate;
use crate::observability::stage_metrics::observe_gateway_stage_ms;
use aether_data_contracts::repository::candidate_selection::{
    StoredMinimalCandidateSelectionRow, StoredPoolKeyCandidateOrder,
    StoredPoolKeyCandidateRowsByKeyIdsQuery, StoredPoolKeyCandidateRowsQuery,
};
use aether_scheduling_routing::RankingOverlay;
use std::collections::BTreeMap;
use tracing::warn;

/// The validated list is bounded by MAX_ROUTING_ALLOWED_KEYS. Preserve its
/// insertion order and resolve format overrides only once for each ID.
pub(super) struct RoutingKeys {
    ids: Vec<String>,
    priorities: BTreeMap<String, Option<i32>>,
}

impl RoutingKeys {
    pub(super) fn new(overlay: &RankingOverlay, format: &str) -> Option<Self> {
        if overlay.allowed_keys.is_empty() {
            return None;
        }
        let mut priorities = BTreeMap::new();
        let mut ids = Vec::with_capacity(overlay.allowed_keys.len());
        for id in &overlay.allowed_keys {
            if let std::collections::btree_map::Entry::Vacant(entry) = priorities.entry(id.clone())
            {
                ids.push(id.clone());
                entry.insert(
                    overlay
                        .key_priority_override_for_format(id, format)
                        .or_else(|| overlay.key_priority_overrides.get(id).copied()),
                );
            }
        }
        Some(Self { ids, priorities })
    }

    fn priority(&self, id: &str, fallback: i32) -> i32 {
        self.priorities
            .get(id)
            .copied()
            .flatten()
            .unwrap_or(fallback)
    }
}

impl PoolKeyCursor<'_> {
    pub(super) fn key_allowed(&self, id: &str) -> bool {
        self.routing_keys
            .as_ref()
            .is_none_or(|keys| keys.priorities.contains_key(id))
    }

    pub(super) async fn next_page_candidates(
        &mut self,
    ) -> Option<Vec<EligibleLocalExecutionCandidate>> {
        if self.routing_keys.is_some() {
            return self.next_routing_allowed_candidates().await;
        }

        if !self.score_phase_exhausted {
            if let Some(score_candidates) = self.next_score_candidates().await {
                if !score_candidates.is_empty() {
                    return Some(score_candidates);
                }
            }
        }

        let limit = self.scan.page_limit()?;
        let query = StoredPoolKeyCandidateRowsQuery {
            api_format: self.group.candidate.endpoint_api_format.clone(),
            provider_id: self.group.candidate.provider_id.clone(),
            endpoint_id: self.group.candidate.endpoint_id.clone(),
            model_id: self.group.candidate.model_id.clone(),
            selected_provider_model_name: self.group.candidate.selected_provider_model_name.clone(),
            order: self.pool_key_order.clone(),
            offset: self.next_offset,
            limit,
        };
        let page_started_at = std::time::Instant::now();
        let result = self
            .state
            .app()
            .list_pool_key_candidate_rows_for_group(&query)
            .await;
        observe_gateway_stage_ms(
            "pool_fallback_load",
            page_started_at.elapsed().as_millis() as u64,
        );
        let rows = match result {
            Ok(rows) => rows,
            Err(err) => {
                warn!(
                    event_name = "pool_group_key_page_load_failed",
                    log_type = "event",
                    provider_id = %self.group.candidate.provider_id,
                    endpoint_id = %self.group.candidate.endpoint_id,
                    model_id = %self.group.candidate.model_id,
                    selected_provider_model_name = %self.group.candidate.selected_provider_model_name,
                    offset = self.next_offset,
                    limit,
                    error = ?err,
                    "gateway pool scheduler failed to read pool key page"
                );
                return None;
            }
        };
        if rows.is_empty() {
            return None;
        }

        // Advance from the raw page boundary, even if validation later
        // rejects every item. The ranking stage may reorder or truncate it.
        match &self.pool_key_order {
            StoredPoolKeyCandidateOrder::LoadBalance { seed }
            | StoredPoolKeyCandidateOrder::LoadBalanceAfter { seed, .. } => {
                self.pool_key_order = StoredPoolKeyCandidateOrder::LoadBalanceAfter {
                    seed: seed.clone(),
                    after_key_id: rows.last()?.key_id.clone(),
                };
            }
            _ => {
                let row_count = u32::try_from(rows.len()).unwrap_or(u32::MAX);
                self.next_offset = self.next_offset.saturating_add(row_count);
            }
        }
        Some(self.build_page_eligible_candidates(rows).await)
    }

    async fn routing_rows(
        &self,
        key_ids: Vec<String>,
    ) -> Option<Vec<StoredMinimalCandidateSelectionRow>> {
        let query = StoredPoolKeyCandidateRowsByKeyIdsQuery {
            api_format: self.group.candidate.endpoint_api_format.clone(),
            provider_id: self.group.candidate.provider_id.clone(),
            endpoint_id: self.group.candidate.endpoint_id.clone(),
            model_id: self.group.candidate.model_id.clone(),
            selected_provider_model_name: self.group.candidate.selected_provider_model_name.clone(),
            key_ids,
        };
        match self
            .state
            .app()
            .list_pool_key_candidate_rows_for_group_key_ids(&query)
            .await
        {
            Ok(rows) => Some(rows),
            Err(err) => {
                warn!(
                    event_name = "pool_group_routing_key_load_failed",
                    log_type = "event",
                    provider_id = %self.group.candidate.provider_id,
                    endpoint_id = %self.group.candidate.endpoint_id,
                    model_id = %self.group.candidate.model_id,
                    allowed_key_count = query.key_ids.len(),
                    error = ?err,
                    "gateway pool scheduler failed to materialize routing-allowed pool keys"
                );
                None
            }
        }
    }

    async fn next_routing_allowed_candidates(
        &mut self,
    ) -> Option<Vec<EligibleLocalExecutionCandidate>> {
        loop {
            let limit = self.scan.page_limit()? as usize;
            let routing_keys = self.routing_keys.as_ref()?;
            let key_ids = &routing_keys.ids;
            let has_buffered_rows = self
                .routing_allowed_rows
                .as_ref()
                .is_some_and(|rows| !rows.is_empty());
            if !has_buffered_rows && self.routing_allowed_key_offset >= key_ids.len() {
                return None;
            }
            if matches!(
                self.pool_key_order,
                StoredPoolKeyCandidateOrder::InternalPriority
            ) && self.routing_allowed_rows.is_none()
            {
                let mut rows = self.routing_rows(key_ids.clone()).await?;
                rows.sort_by(|left, right| {
                    routing_keys
                        .priority(&left.key_id, left.key_internal_priority)
                        .cmp(&routing_keys.priority(&right.key_id, right.key_internal_priority))
                        .then_with(|| left.key_id.cmp(&right.key_id))
                });
                self.routing_allowed_key_offset = key_ids.len();
                self.routing_allowed_rows = Some(rows.into());
            }

            let rows = if let Some(rows) = self.routing_allowed_rows.as_mut() {
                let page_len = limit.min(rows.len());
                rows.drain(..page_len).collect::<Vec<_>>()
            } else {
                let end = self
                    .routing_allowed_key_offset
                    .saturating_add(limit)
                    .min(key_ids.len());
                let page_key_ids = key_ids[self.routing_allowed_key_offset..end].to_vec();
                self.routing_allowed_key_offset = end;
                self.routing_rows(page_key_ids).await?
            };
            if rows.is_empty() {
                if self.routing_allowed_rows.is_some() {
                    return None;
                }
                continue;
            }

            return Some(self.build_page_eligible_candidates(rows).await);
        }
    }
}

#[cfg(test)]
mod tests;
