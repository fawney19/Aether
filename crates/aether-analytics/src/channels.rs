use crate::{Calendar, Usd};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

/// Channel attempts belong to the executing provider. Request outcomes belong to
/// the first attempted provider. A recovered request counts exactly once.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChannelRow {
    pub day: NaiveDate,
    pub provider_id: Option<String>,
    pub label: Option<String>,
    pub attempts: u64,
    pub attempt_success: u64,
    pub attempts_failed: u64,
    pub first_attempts: u64,
    pub first_success: u64,
    pub retried: u64,
    pub recovered: u64,
    pub final_success: u64,
    pub final_failed: u64,
    pub cancelled: u64,
    pub missing_trace: u64,
    pub latency_samples: u64,
    pub latency_p95_ms: Option<f64>,
    pub first_byte_samples: u64,
    pub first_byte_p95_ms: Option<f64>,
    pub upstream_cost: Option<Usd>,
    pub cost_samples: u64,
    pub final_requests: u64,
    pub rate_limited: u64,
    pub upstream_errors: u64,
}
/// One entry per pair, counting only the first success after an initial failure.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Recovery {
    pub from_id: Option<String>,
    pub from_name: Option<String>,
    pub to_id: Option<String>,
    pub to_name: Option<String>,
    pub requests: u64,
}

#[derive(Debug, Default)]
pub struct ChannelSnapshot {
    pub generated_at: DateTime<Utc>,
    pub summary: Vec<ChannelRow>,
    pub providers: Vec<ChannelRow>,
    pub recoveries: Vec<Recovery>,
    pub gaps: Vec<NaiveDate>,
}
#[derive(Debug, Serialize)]
pub struct ChannelReport {
    pub date: NaiveDate,
    pub timezone: String,
    pub generated_at: DateTime<Utc>,
    pub series: Vec<ChannelRow>,
    pub providers: Vec<ChannelRow>,
    pub recoveries: Vec<Recovery>,
    pub gaps: Vec<NaiveDate>,
}
pub fn channel_report(calendar: &Calendar, snapshot: ChannelSnapshot) -> ChannelReport {
    let mut rows: std::collections::BTreeMap<_, _> =
        snapshot.summary.into_iter().map(|r| (r.day, r)).collect();
    let series = (calendar.day - chrono::Days::new(6))
        .iter_days()
        .take(7)
        .map(|day| {
            rows.remove(&day).unwrap_or(ChannelRow {
                day,
                ..Default::default()
            })
        })
        .collect();
    let mut recoveries = snapshot.recoveries;
    recoveries.sort_by(|a, b| {
        b.requests
            .cmp(&a.requests)
            .then_with(|| a.from_id.cmp(&b.from_id))
            .then_with(|| a.to_id.cmp(&b.to_id))
    });
    recoveries.truncate(100);
    ChannelReport {
        recoveries,
        date: calendar.day,
        timezone: calendar.timezone.name().into(),
        generated_at: snapshot.generated_at,
        series,
        providers: snapshot.providers,
        gaps: snapshot.gaps,
    }
}
