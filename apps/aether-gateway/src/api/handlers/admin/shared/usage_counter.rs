use aether_data_contracts::repository::usage::UsageCounterHealthSnapshot;
use serde_json::{json, Value};

pub(crate) fn build_admin_usage_counter_health_payload(
    snapshot: &UsageCounterHealthSnapshot,
    now_unix_secs: u64,
) -> Value {
    let oldest_pending_age_secs = snapshot
        .oldest_pending_created_at_unix_secs
        .map(|created_at| now_unix_secs.saturating_sub(created_at));
    let status = match (snapshot.pending_rows, oldest_pending_age_secs) {
        (0, _) => "idle",
        (_, Some(age)) if age >= 60 => "backlogged",
        _ => "catching_up",
    };

    json!({
        "status": status,
        "outbox_pending_rows": snapshot.pending_rows,
        "outbox_processed_rows": snapshot.processed_rows,
        "oldest_pending_created_at_unix_secs": snapshot.oldest_pending_created_at_unix_secs,
        "oldest_pending_age_secs": oldest_pending_age_secs,
        "latest_processed_at_unix_secs": snapshot.latest_processed_at_unix_secs,
        "pending_by_kind": snapshot.pending_by_kind,
    })
}

#[cfg(test)]
mod tests;
