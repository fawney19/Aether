use std::sync::{Arc, LazyLock};

#[cfg(test)]
use serde_json::Value;

#[doc(hidden)]
pub use crate::facts::UsageCaptureRetention as UsageEventCaptureRetention;
pub use crate::facts::{
    usage_json_heap_estimate as json_heap_estimate,
    UsageCaptureMemoryBudget as EventCaptureMemoryBudget,
};

const DEFAULT_CAPTURE_MEMORY_BUDGET_BYTES: usize = 128 * 1024 * 1024;

static CAPTURE_MEMORY_BUDGET: LazyLock<Arc<EventCaptureMemoryBudget>> = LazyLock::new(|| {
    let limit = std::env::var("AETHER_USAGE_EVENT_CAPTURE_MEMORY_BUDGET_BYTES")
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(DEFAULT_CAPTURE_MEMORY_BUDGET_BYTES);
    Arc::new(EventCaptureMemoryBudget::new(limit))
});

pub fn shared_capture_memory_budget() -> Arc<EventCaptureMemoryBudget> {
    Arc::clone(&CAPTURE_MEMORY_BUDGET)
}

pub fn capture_memory_metrics() -> (usize, usize, u64) {
    CAPTURE_MEMORY_BUDGET.snapshot()
}
#[cfg(test)]
mod tests;
