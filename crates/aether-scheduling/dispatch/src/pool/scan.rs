use super::PoolWindowConfig;

/// One request's pool scan. Duplicate rows and rejected accounts still consume
/// physical reads. Only distinct, admitted accounts count against the fallback
/// window, and a hard rejection may release that slot for another candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolScanBudget {
    window: PoolWindowConfig,
    absolute_max: u32,
    scanned: u32,
    charged: u32,
}

impl PoolScanBudget {
    pub fn new(window: PoolWindowConfig, fallback_limit: u64) -> Self {
        let mut window = window.normalized();
        let absolute_max = u32::try_from(fallback_limit)
            .unwrap_or(u32::MAX)
            .max(window.window_size);
        window.max_scan = window.max_scan.min(absolute_max);
        Self {
            window,
            absolute_max,
            scanned: 0,
            charged: 0,
        }
    }

    pub fn window(&self) -> PoolWindowConfig {
        self.window
    }

    pub fn scanned_keys(&self) -> u32 {
        self.scanned
    }

    pub fn budget_scanned_keys(&self) -> u32 {
        self.charged
    }

    pub fn absolute_max_scanned_keys(&self) -> u32 {
        self.absolute_max
    }

    pub fn page_limit(&self) -> Option<u32> {
        self.limit(self.window.max_scan.saturating_sub(self.charged))
    }

    /// Ranked lookups have their own top-N budget. Missing score rows do not
    /// materialize keys, so only the ranked cursor advances for those rows.
    pub fn score_limit(&self, remaining_scores: u32) -> Option<u32> {
        self.limit(remaining_scores)
    }

    fn limit(&self, remaining: u32) -> Option<u32> {
        let count = self
            .window
            .page_size
            .min(remaining)
            .min(self.absolute_max.saturating_sub(self.scanned));
        (count > 0).then_some(count)
    }

    pub fn record_page(&mut self, materialized: usize, distinct: usize) {
        self.scanned = self
            .scanned
            .saturating_add(u32::try_from(materialized).unwrap_or(u32::MAX));
        self.charged = self
            .charged
            .saturating_add(u32::try_from(distinct.min(materialized)).unwrap_or(u32::MAX));
    }

    pub fn release(&mut self, count: usize) {
        self.charged = self
            .charged
            .saturating_sub(u32::try_from(count).unwrap_or(u32::MAX));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(limit: u64) -> PoolScanBudget {
        PoolScanBudget::new(
            PoolWindowConfig {
                window_size: 2,
                page_size: 4,
                max_scan: 6,
            },
            limit,
        )
    }

    #[test]
    fn duplicate_rows_and_released_slots_cannot_bypass_hard_cap() {
        let mut scan = scan(9);
        scan.record_page(4, 3);
        assert_eq!(scan.page_limit(), Some(3));
        scan.record_page(3, 3);
        assert_eq!(scan.page_limit(), None);
        assert_eq!(scan.score_limit(4), Some(2));
        scan.release(5);
        assert_eq!(scan.page_limit(), Some(2));
        scan.record_page(2, 0);
        scan.release(usize::MAX);
        assert_eq!(scan.budget_scanned_keys(), 0);
        assert_eq!(scan.scanned_keys(), 9);
        assert_eq!(scan.page_limit(), None);
        assert_eq!(scan.score_limit(1), None);
    }

    #[test]
    fn limits_allow_at_least_one_window_and_saturate() {
        let mut small = scan(1);
        assert_eq!(small.page_limit(), Some(2));
        small.record_page(1, 1);
        assert_eq!(small.score_limit(0), None);
        assert_eq!(small.score_limit(12), Some(1));
        let mut large = scan(u64::MAX);
        assert_eq!(large.absolute_max_scanned_keys(), u32::MAX);
        large.record_page(1, 1);
        large.record_page(usize::MAX, usize::MAX);
        assert_eq!(large.scanned_keys(), u32::MAX);
        assert_eq!(large.budget_scanned_keys(), u32::MAX);
        assert_eq!(large.page_limit(), None);
    }

    #[test]
    fn ranked_misses_are_free_and_do_not_disable_fallback() {
        let mut scan = scan(20);
        assert_eq!(scan.score_limit(8), Some(4));
        scan.record_page(0, 0);
        assert_eq!(scan.score_limit(2), Some(2));
        scan.record_page(2, 2);
        assert_eq!(scan.score_limit(0), None);
        assert_eq!(scan.page_limit(), Some(4));
    }
}
