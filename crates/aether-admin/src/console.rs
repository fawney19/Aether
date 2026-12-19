//! Wire types shared by Rust console handlers and the gateway.

/// Shared output for both page-number and offset queries. An omitted count
/// would be ambiguous, so a one-row lookahead explicitly returns total: null.
#[derive(Debug, serde::Serialize)]
pub struct Pagination {
    total: Option<u64>,
    limit: u64,
    offset: u64,
    has_more: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    total_is_estimated: bool,
}

impl Pagination {
    pub fn range(total: u64, limit: u64, offset: u64) -> Self {
        Self {
            total: Some(total),
            limit,
            offset,
            has_more: limit > 0 && offset.saturating_add(limit) < total,
            total_is_estimated: false,
        }
    }

    pub fn offset(total: u64, limit: usize, offset: usize) -> Self {
        Self::range(total, limit as u64, offset as u64)
    }

    pub fn page(total: u64, page: usize, page_size: usize) -> Self {
        let offset = page.saturating_sub(1).saturating_mul(page_size);
        Self::offset(total, page_size, offset)
    }

    pub fn window(limit: usize, offset: usize, has_more: bool) -> Self {
        Self {
            total: None,
            limit: limit as u64,
            offset: offset as u64,
            has_more,
            total_is_estimated: false,
        }
    }

    pub fn estimated(mut self, estimated: bool) -> Self {
        self.total_is_estimated = estimated;
        self
    }
}

/// Counts for completed synchronous operations. A skipped input was not
/// attempted. Unknown outcomes must never be reported as successful.
#[derive(Debug, serde::Serialize)]
pub struct BatchSummary {
    total: usize,
    succeeded: usize,
    failed: usize,
    skipped: usize,
    uncertain: usize,
}

impl BatchSummary {
    pub fn new(succeeded: usize, failed: usize, skipped: usize) -> Self {
        Self {
            total: succeeded + failed + skipped,
            succeeded,
            failed,
            skipped,
            uncertain: 0,
        }
    }

    /// Count duplicate inputs or items excluded by selection rules separately.
    pub fn for_inputs(submitted: usize, succeeded: usize, failed: usize) -> Self {
        Self::new(
            succeeded,
            failed,
            submitted.saturating_sub(succeeded + failed),
        )
    }

    /// Legacy user mutations count both pending and unknown outcomes as failures.
    /// Split them out without double counting or changing the legacy fields.
    pub fn interrupted(
        succeeded: usize,
        failures: usize,
        pending: usize,
        uncertain: usize,
    ) -> Self {
        let mut counts = Self::new(
            succeeded,
            failures.saturating_sub(pending + uncertain),
            pending,
        );
        counts.total += uncertain;
        counts.uncertain = uncertain;
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn batch_counts_keep_unknown_results_out_of_confirmed_failures() {
        assert_eq!(
            json!(BatchSummary::interrupted(3, 5, 2, 1)),
            json!({"total": 8, "succeeded": 3, "failed": 2, "skipped": 2, "uncertain": 1})
        );
        assert_eq!(
            json!(BatchSummary::for_inputs(5, 2, 1)),
            json!({"total": 5, "succeeded": 2, "failed": 1, "skipped": 2, "uncertain": 0})
        );
    }

    #[test]
    fn pagination_represents_bounds_and_unknown_totals_without_guessing() {
        let expected = json!({"total":11, "limit":5, "offset":5, "has_more":true});
        assert_eq!(json!(Pagination::page(11, 2, 5)), expected);
        assert_eq!(json!(Pagination::offset(11, 5, 5)), expected);
        assert_eq!(
            json!(Pagination::window(3, 7, false)),
            json!({"total":null,"limit":3,"offset":7,"has_more":false})
        );
        assert!(!Pagination::offset(10, 5, 5).has_more);
        assert!(!Pagination::offset(10, 5, 11).has_more);
        assert!(!Pagination::range(u64::MAX, 10, u64::MAX - 5).has_more);
        assert!(!Pagination::page(0, usize::MAX, 5).has_more);
        assert_eq!(
            json!(Pagination::offset(30, 5, 2).estimated(true))["total_is_estimated"],
            true
        );
    }
}
