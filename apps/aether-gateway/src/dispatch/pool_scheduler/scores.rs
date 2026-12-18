//! Score-first pages and best-effort feedback about scheduling demand.

use super::PoolKeyCursor;
use crate::execution::serving::{provider_key_pool_score_scope, EligibleLocalExecutionCandidate};
use crate::infrastructure::clock::current_unix_ms;
use crate::observability::stage_metrics::observe_gateway_stage_ms;
use aether_data_contracts::repository::candidate_selection::StoredPoolKeyCandidateRowsByKeyIdsQuery;
use aether_data_contracts::repository::pool_scores::{
    ListRankedPoolMembersQuery, PoolMemberHardState, PoolMemberIdentity,
    PoolMemberScheduleFeedback, PoolScoreScope, RankedPoolMember, POOL_KIND_PROVIDER_KEY_POOL,
};
use std::sync::{Arc, LazyLock};
use tokio::sync::Semaphore;
use tracing::{debug, warn};

static POOL_SCORE_SCHEDULE_INTEREST_SEMAPHORE: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(POOL_SCORE_SCHEDULE_INTEREST_CONCURRENCY)));
const POOL_SCORE_SCHEDULE_INTEREST_CONCURRENCY: usize = 4;
const POOL_SCORE_SCHEDULE_INTEREST_MAX_PER_BATCH: usize = 16;
const POOL_SCORE_SCHEDULE_INTEREST_MIN_INTERVAL_SECS: u64 = 60;

impl PoolKeyCursor<'_> {
    pub(super) async fn next_score_candidates(
        &mut self,
    ) -> Option<Vec<EligibleLocalExecutionCandidate>> {
        if self.score_phase_exhausted {
            return None;
        }
        let remaining = self.score_top_n.saturating_sub(self.score_next_offset);
        let Some(limit) = self.scan.score_limit(remaining) else {
            self.score_phase_exhausted = true;
            return None;
        };
        let scope = provider_key_pool_score_scope();
        let query = ListRankedPoolMembersQuery {
            pool_kind: POOL_KIND_PROVIDER_KEY_POOL.to_string(),
            pool_id: self.group.candidate.provider_id.clone(),
            capability: scope.capability.clone(),
            scope_kind: scope.scope_kind.clone(),
            scope_id: scope.scope_id.clone(),
            hard_states: vec![PoolMemberHardState::Available, PoolMemberHardState::Unknown],
            probe_statuses: None,
            offset: self.score_next_offset as usize,
            limit: limit as usize,
        };
        let score_started_at = std::time::Instant::now();
        let scores = match self
            .state
            .app()
            .data
            .list_ranked_pool_candidates(&query)
            .await
        {
            Ok(scores) => scores,
            Err(err) => {
                observe_gateway_stage_ms(
                    "pool_score_load",
                    score_started_at.elapsed().as_millis() as u64,
                );
                warn!(
                    event_name = "pool_group_score_load_failed",
                    log_type = "event",
                    provider_id = %self.group.candidate.provider_id,
                    endpoint_id = %self.group.candidate.endpoint_id,
                    model_id = %self.group.candidate.model_id,
                    selected_provider_model_name = %self.group.candidate.selected_provider_model_name,
                    error = ?err,
                    "gateway pool scheduler failed to read ranked pool member scores"
                );
                self.score_phase_exhausted = true;
                return None;
            }
        };
        observe_gateway_stage_ms(
            "pool_score_load",
            score_started_at.elapsed().as_millis() as u64,
        );
        if scores.is_empty() {
            self.score_phase_exhausted = true;
            return None;
        }
        let score_count = u32::try_from(scores.len()).unwrap_or(u32::MAX);
        self.score_next_offset = self.score_next_offset.saturating_add(score_count);
        if score_count < limit || self.score_next_offset >= self.score_top_n {
            self.score_phase_exhausted = true;
        }

        self.spawn_score_schedule_interest_recording(&query, &scores);

        let key_ids = scores
            .iter()
            .map(|score| score.member_id.clone())
            .collect::<Vec<_>>();
        let rows_query = StoredPoolKeyCandidateRowsByKeyIdsQuery {
            api_format: self.group.candidate.endpoint_api_format.clone(),
            provider_id: self.group.candidate.provider_id.clone(),
            endpoint_id: self.group.candidate.endpoint_id.clone(),
            model_id: self.group.candidate.model_id.clone(),
            selected_provider_model_name: self.group.candidate.selected_provider_model_name.clone(),
            key_ids,
        };
        let rows_started_at = std::time::Instant::now();
        let rows = match self
            .state
            .app()
            .list_pool_key_candidate_rows_for_group_key_ids(&rows_query)
            .await
        {
            Ok(rows) => rows,
            Err(err) => {
                observe_gateway_stage_ms(
                    "pool_score_key_rows",
                    rows_started_at.elapsed().as_millis() as u64,
                );
                warn!(
                    event_name = "pool_group_score_key_load_failed",
                    log_type = "event",
                    provider_id = %self.group.candidate.provider_id,
                    endpoint_id = %self.group.candidate.endpoint_id,
                    model_id = %self.group.candidate.model_id,
                    selected_provider_model_name = %self.group.candidate.selected_provider_model_name,
                    score_count = scores.len(),
                    error = ?err,
                    "gateway pool scheduler failed to materialize ranked pool keys"
                );
                self.score_phase_exhausted = true;
                return None;
            }
        };
        observe_gateway_stage_ms(
            "pool_score_key_rows",
            rows_started_at.elapsed().as_millis() as u64,
        );
        let missing_score_count = scores.len().saturating_sub(rows.len());
        if missing_score_count > 0 {
            *self
                .skip_reason_counts
                .entry("pool_score_member_missing")
                .or_insert(0) += u32::try_from(missing_score_count).unwrap_or(u32::MAX);
        }
        Some(self.build_page_eligible_candidates(rows).await)
    }

    fn spawn_score_schedule_interest_recording(
        &mut self,
        query: &ListRankedPoolMembersQuery,
        scores: &[RankedPoolMember],
    ) {
        if scores.is_empty()
            || self.score_schedule_interest_count >= POOL_SCORE_SCHEDULE_INTEREST_MAX_PER_BATCH
            || !self.state.app().data.has_pool_score_writer()
        {
            return;
        }

        let remaining_interest_budget = POOL_SCORE_SCHEDULE_INTEREST_MAX_PER_BATCH
            .saturating_sub(self.score_schedule_interest_count);
        let scheduled_at = current_unix_ms() / 1000;
        let provider_id = self.group.candidate.provider_id.clone();
        let endpoint_id = self.group.candidate.endpoint_id.clone();
        let model_id = self.group.candidate.model_id.clone();
        let feedback = scores
            .iter()
            .filter(|score| {
                score.last_scheduled_at.is_none_or(|last_scheduled_at| {
                    scheduled_at.saturating_sub(last_scheduled_at)
                        >= POOL_SCORE_SCHEDULE_INTEREST_MIN_INTERVAL_SECS
                })
            })
            .take(remaining_interest_budget)
            .map(|score| PoolMemberScheduleFeedback {
                identity: PoolMemberIdentity {
                    pool_kind: query.pool_kind.clone(),
                    pool_id: query.pool_id.clone(),
                    member_kind: score.member_kind.clone(),
                    member_id: score.member_id.clone(),
                },
                scope: Some(PoolScoreScope {
                    capability: query.capability.clone(),
                    scope_kind: query.scope_kind.clone(),
                    scope_id: query.scope_id.clone(),
                }),
                scheduled_at,
                succeeded: None,
                hard_state: None,
                score_delta: None,
                score_reason_patch: Some(serde_json::json!({
                    "last_schedule_interest": {
                        "provider_id": provider_id.as_str(),
                        "endpoint_id": endpoint_id.as_str(),
                        "model_id": model_id.as_str()
                    }
                })),
            })
            .collect::<Vec<_>>();
        let score_count = feedback.len();
        if feedback.is_empty() {
            return;
        }

        let Ok(permit) = POOL_SCORE_SCHEDULE_INTEREST_SEMAPHORE
            .clone()
            .try_acquire_owned()
        else {
            debug!(
                event_name = "pool_group_score_interest_dropped",
                log_type = "event",
                provider_id = %self.group.candidate.provider_id,
                endpoint_id = %self.group.candidate.endpoint_id,
                model_id = %self.group.candidate.model_id,
                score_count = scores.len(),
                "gateway pool scheduler dropped score schedule interest because the background writer is saturated"
            );
            return;
        };
        self.score_schedule_interest_count = self
            .score_schedule_interest_count
            .saturating_add(score_count);

        let app = self.state.app().clone();

        tokio::spawn(async move {
            let _permit = permit;
            let mut failed = 0usize;
            for feedback in feedback {
                let result = app
                    .data
                    .record_pool_member_schedule_feedback(feedback)
                    .await;
                if result.is_err() {
                    failed += 1;
                }
            }
            if failed > 0 {
                warn!(
                    event_name = "pool_group_score_interest_update_failed",
                    log_type = "event",
                    provider_id = %provider_id,
                    endpoint_id = %endpoint_id,
                    model_id = %model_id,
                    failed_count = failed,
                    score_count,
                    "gateway pool scheduler failed to record some pool score schedule interests"
                );
            }
        });
    }
}
