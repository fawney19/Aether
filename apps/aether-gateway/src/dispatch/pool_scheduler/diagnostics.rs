//! Per-request skip counts and terminal diagnostics.

use super::PoolKeyCursor;
use crate::execution::serving::{
    record_local_runtime_candidate_skip_reason, SkippedLocalExecutionCandidate,
};
use aether_scheduling_pool::{
    POOL_ACCOUNT_BLOCKED_SKIP_REASON, POOL_ACCOUNT_EXHAUSTED_SKIP_REASON,
};
use tracing::warn;

impl PoolKeyCursor<'_> {
    pub(crate) fn take_skipped_candidates(&mut self) -> Vec<SkippedLocalExecutionCandidate> {
        std::mem::take(&mut self.skipped_candidates)
    }

    pub(crate) fn exhausted_group_skipped_candidate(
        &self,
    ) -> Option<SkippedLocalExecutionCandidate> {
        if self.returned_key_count > 0 {
            return None;
        }

        let skip_reason_counts = self
            .skip_reason_counts
            .iter()
            .map(|(reason, count)| ((*reason).to_string(), serde_json::json!(count)))
            .collect::<serde_json::Map<String, serde_json::Value>>();
        Some(SkippedLocalExecutionCandidate {
            candidate: self.group.candidate.clone(),
            skip_reason: self.runtime_miss_pool_exhaustion_skip_reason(),
            transport: Some(self.group.transport.clone()),
            ranking: self.group.ranking.clone(),
            extra_data: Some(serde_json::json!({
                "pool_group_exhaustion": {
                    "scanned_keys": self.scan.scanned_keys(),
                    "budget_scanned_keys": self.scan.budget_scanned_keys(),
                    "skip_reason_counts": skip_reason_counts,
                }
            })),
        })
    }

    pub(crate) fn log_exhausted(&mut self) {
        if self.exhausted_logged {
            return;
        }
        self.exhausted_logged = true;
        warn!(
            event_name = "pool_group_exhausted",
            log_type = "event",
            provider_id = %self.group.candidate.provider_id,
            endpoint_id = %self.group.candidate.endpoint_id,
            model_id = %self.group.candidate.model_id,
            scanned_keys = self.scan.scanned_keys(),
            budget_scanned_keys = self.scan.budget_scanned_keys(),
            max_scanned_keys = self.scan.window().max_scan,
            absolute_max_scanned_keys = self.scan.absolute_max_scanned_keys(),
            skip_reason_counts = ?self.skip_reason_counts,
            "gateway pool scheduler exhausted pool group without a schedulable key"
        );
        self.record_runtime_miss_pool_exhaustion_skip_reason();
    }

    fn record_runtime_miss_pool_exhaustion_skip_reason(&mut self) {
        if self.exhaustion_skip_recorded
            || !self.record_runtime_miss_diagnostic
            || self.returned_key_count > 0
        {
            return;
        }
        let Some(trace_id) = self.runtime_miss_trace_id.as_deref() else {
            return;
        };
        self.exhaustion_skip_recorded = true;
        if self.skip_reason_counts.is_empty() {
            record_local_runtime_candidate_skip_reason(
                self.state.app(),
                trace_id,
                "pool_group_exhausted",
            );
            return;
        }
        for reason in self.skip_reason_counts.keys() {
            record_local_runtime_candidate_skip_reason(self.state.app(), trace_id, reason);
        }
    }

    fn runtime_miss_pool_exhaustion_skip_reason(&self) -> &'static str {
        let mut selected_reason = "pool_group_exhausted";
        let mut selected_count = 0;
        for (reason, count) in &self.skip_reason_counts {
            if *count > selected_count {
                selected_reason = *reason;
                selected_count = *count;
            }
        }
        selected_reason
    }

    pub(super) fn record_skip_reason(&mut self, reason: &'static str) {
        *self.skip_reason_counts.entry(reason).or_insert(0) += 1;
    }

    pub(super) fn record_skipped_candidates(
        &mut self,
        skipped_candidates: &[SkippedLocalExecutionCandidate],
    ) {
        for skipped_candidate in skipped_candidates {
            self.record_skip_reason(skipped_candidate.skip_reason);
        }
        let prefiltered_count = skipped_candidates
            .iter()
            .filter(|candidate| pool_skip_reason_releases_scan_budget(candidate.skip_reason))
            .count();
        self.scan.release(prefiltered_count);
    }
}

fn pool_skip_reason_releases_scan_budget(skip_reason: &str) -> bool {
    matches!(
        skip_reason,
        POOL_ACCOUNT_EXHAUSTED_SKIP_REASON | POOL_ACCOUNT_BLOCKED_SKIP_REASON
    )
}
