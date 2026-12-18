use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aether_data_contracts::repository::usage::StoredUsageDashboardAnalytics;

const FRESH_FOR: Duration = Duration::from_secs(5 * 60);
const FAILURE_BACKOFF: Duration = Duration::from_secs(10);

#[derive(Debug, Default)]
pub(crate) struct OverviewTotalCache {
    state: Mutex<CacheState>,
}

#[derive(Debug, Default)]
struct CacheState {
    value: Option<(Instant, Arc<StoredUsageDashboardAnalytics>)>,
    refreshing: bool,
    retry_after: Option<Instant>,
}

pub(crate) enum OverviewTotalRead {
    Pending,
    Failed,
    Ready {
        snapshot: Arc<StoredUsageDashboardAnalytics>,
        stale: bool,
    },
}

/// Owns the single refresh slot even if the request that launched it disconnects.
/// Dropping a cancelled or panicking worker also releases the slot with backoff.
pub(crate) struct OverviewTotalRefresh {
    cache: Arc<OverviewTotalCache>,
    completed: bool,
}

impl OverviewTotalCache {
    pub(crate) fn read(
        self: &Arc<Self>,
        now: Instant,
    ) -> (OverviewTotalRead, Option<OverviewTotalRefresh>) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let fresh = state
            .value
            .as_ref()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) < FRESH_FOR);
        let retry_allowed = state.retry_after.is_none_or(|after| now >= after);
        let refresh = if !fresh && !state.refreshing && retry_allowed {
            state.refreshing = true;
            Some(OverviewTotalRefresh {
                cache: Arc::clone(self),
                completed: false,
            })
        } else {
            None
        };
        let result = match &state.value {
            Some((_, snapshot)) => OverviewTotalRead::Ready {
                snapshot: Arc::clone(snapshot),
                stale: !fresh,
            },
            None if state.refreshing => OverviewTotalRead::Pending,
            None => OverviewTotalRead::Failed,
        };
        (result, refresh)
    }
}

impl OverviewTotalRefresh {
    pub(crate) fn finish(mut self, snapshot: Option<StoredUsageDashboardAnalytics>, now: Instant) {
        let mut state = self
            .cache
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.refreshing = false;
        if let Some(snapshot) = snapshot {
            state.value = Some((now, Arc::new(snapshot)));
            state.retry_after = None;
        } else {
            state.retry_after = Some(now + FAILURE_BACKOFF);
        }
        self.completed = true;
    }
}

impl Drop for OverviewTotalRefresh {
    fn drop(&mut self) {
        if !self.completed {
            let mut state = self
                .cache
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            state.refreshing = false;
            state.retry_after = Some(Instant::now() + FAILURE_BACKOFF);
        }
    }
}

#[cfg(test)]
mod tests;
