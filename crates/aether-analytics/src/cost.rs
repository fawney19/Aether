use crate::{Breakdown, Calendar, DailyQuery, Scope, Usd};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Already grouped by reporting day. Amounts reflect the original settlement, never current prices.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Totals {
    pub requests: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub settled: u64,
    pub voided: u64,
    pub priced: u64,
    pub allocated: u64,
    pub measured: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub rated: Option<Usd>,
    pub billable: Option<Usd>,
    pub quota: Option<Usd>,
    pub gift: Option<Usd>,
    pub recharge: Option<Usd>,
    pub overdraft: Option<Usd>,
    pub wallet_consumed: Option<Usd>,
    pub wallet_debit: Option<Usd>,
    pub first_byte_samples: u64,
    pub first_byte_sum_ms: f64,
    pub response_samples: u64,
    pub response_sum_ms: f64,
    pub cache_samples: u64,
    pub cache_full: Option<Usd>,
    pub cache_read: Option<Usd>,
    pub cache_write: Option<Usd>,
}

impl Totals {
    fn normalize(&mut self) {
        if self.requests == self.voided {
            self.rated = Some(Usd::ZERO);
            self.billable = Some(Usd::ZERO);
            self.quota = Some(Usd::ZERO);
            self.gift = Some(Usd::ZERO);
            self.recharge = Some(Usd::ZERO);
            self.overdraft = Some(Usd::ZERO);
            self.wallet_consumed = Some(Usd::ZERO);
            self.wallet_debit = Some(Usd::ZERO);
        }
    }
    pub fn complete(&self) -> bool {
        self.priced + self.voided == self.requests
            && self.settled == self.priced
            && self.billable.is_some()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Trend {
    pub day: NaiveDate,
    #[serde(flatten)]
    pub totals: Totals,
    pub complete: bool,
    pub history_gap: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Group {
    pub id: Option<String>,
    pub label: Option<String>,
    pub project: Option<String>,
    pub department: Option<String>,
    pub other: bool,
    pub current: Totals,
    pub previous: Totals,
}

#[derive(Debug, Clone, Serialize)]
pub struct Change {
    pub delta: Usd,
    pub volume: Option<Usd>,
    pub per_request: Option<Usd>,
}
fn change(current: &Totals, previous: &Totals) -> Option<Change> {
    if !current.complete() || !previous.complete() {
        return None;
    }
    let delta = current.billable?.difference(previous.billable?)?;
    // New groups have no observed baseline, so their unit cost effect is unknown.
    let volume = previous.billable?.scaled(
        i128::from(current.requests) - i128::from(previous.requests),
        i128::from(previous.requests),
    );
    Some(Change {
        delta,
        volume,
        per_request: volume.and_then(|v| delta.difference(v)),
    })
}
#[derive(Debug, Clone, Serialize)]
pub struct Contribution {
    pub id: Option<String>,
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub department: Option<String>,
    pub other: bool,
    pub current: Totals,
    pub previous: Totals,
    pub change: Option<Change>,
}

#[derive(Debug, Default)]
pub struct DailySnapshot {
    pub captured_at: DateTime<Utc>,
    pub days: BTreeMap<NaiveDate, Totals>,
    pub gaps: BTreeSet<NaiveDate>,
    pub groups: Vec<Group>,
    pub budget: Option<Usd>,
    pub latency_p95_ms: Option<f64>,
    pub first_byte_p95_ms: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct Budget {
    pub limit: Option<Usd>,
    pub spent: Option<Usd>,
    pub complete: bool,
    pub remaining_days: u32,
    pub remaining: Option<Usd>,
    pub daily_allowance: Option<Usd>,
    pub forecast: Option<Usd>,
    pub projected_excess: Option<Usd>,
    pub sample_days: u32,
}

fn budget(calendar: &Calendar, trend: &[Trend], limit: Option<Usd>) -> Budget {
    let month = trend.iter().filter(|d| d.day >= calendar.month);
    let complete = month.clone().all(|d| d.complete);
    let spent = Usd::checked_sum(month.filter_map(|d| d.totals.billable));
    let left = calendar.remaining_days;
    let recent = trend.iter().rev().take(7);
    let samples = recent.clone().filter(|d| d.complete).count();
    let forecast = if !complete {
        None
    } else if left == 0 {
        spent
    } else if samples == 7 && recent.clone().any(|d| d.totals.requests > 0) {
        Usd::checked_sum(recent.filter_map(|d| d.totals.billable))
            .and_then(|sum| sum.scaled(i128::from(left), 7))
            .and_then(|more| Usd::checked_sum([spent?, more].into_iter()))
    } else {
        None
    };
    let remaining = limit
        .filter(|_| complete)
        .and_then(|max| max.difference(spent?));
    let daily_allowance = remaining
        .filter(|_| left > 0)
        .and_then(|v| v.max(Usd::ZERO).divide_truncating(i128::from(left)));
    Budget {
        limit,
        spent,
        complete,
        remaining_days: left,
        remaining,
        daily_allowance,
        forecast,
        projected_excess: forecast
            .and_then(|v| v.difference(limit?))
            .map(|v| v.max(Usd::ZERO)),
        sample_days: samples as u32,
    }
}

#[derive(Debug, Serialize)]
pub struct AllocationChange {
    pub quota: Option<Usd>,
    pub gift: Option<Usd>,
    pub recharge: Option<Usd>,
    pub overdraft: Option<Usd>,
}

fn allocation_change(today: &Trend, previous: &Trend) -> Option<AllocationChange> {
    if [today, previous]
        .iter()
        .any(|d| !d.complete || d.totals.allocated != d.totals.settled)
    {
        return None;
    }
    let field =
        |get: fn(&Totals) -> Option<Usd>| get(&today.totals)?.difference(get(&previous.totals)?);
    Some(AllocationChange {
        quota: field(|d| d.quota),
        gift: field(|d| d.gift),
        recharge: field(|d| d.recharge),
        overdraft: field(|d| d.overdraft),
    })
}

#[derive(Debug, Serialize)]
pub struct DailyReport {
    pub date: NaiveDate,
    pub timezone: String,
    /// Half-open UTC bounds of the selected local day for usage drill-down.
    pub from: DateTime<Utc>,
    pub until: DateTime<Utc>,
    pub scope: &'static str,
    pub currency: &'static str,
    pub generated_at: DateTime<Utc>,
    pub group_by: Breakdown,
    pub series: Vec<Trend>,
    pub groups: Vec<Contribution>,
    pub budget: Budget,
    pub allocation_change: Option<AllocationChange>,
    pub change: Option<Change>,
    pub latency_p95_ms: Option<f64>,
    pub first_byte_p95_ms: Option<f64>,
}
pub fn daily_report(query: &DailyQuery, mut snapshot: DailySnapshot) -> DailyReport {
    let calendar = &query.calendar;
    let personal = matches!(query.scope, Scope::Personal(_));
    let series: Vec<_> = calendar
        .first
        .iter_days()
        .take_while(|d| *d <= calendar.day)
        .map(|day| {
            let mut totals = snapshot.days.remove(&day).unwrap_or_default();
            totals.normalize();
            let history_gap = snapshot.gaps.contains(&day);
            Trend {
                day,
                complete: !history_gap && totals.complete(),
                totals,
                history_gap,
            }
        })
        .collect();
    let current = &series[series.len() - 1];
    let previous = &series[series.len() - 2];
    let valid = current.complete && previous.complete;
    let change_total = if valid {
        change(&current.totals, &previous.totals)
    } else {
        None
    };
    let mut groups: Vec<_> = snapshot
        .groups
        .into_iter()
        .map(|mut row| {
            row.current.normalize();
            row.previous.normalize();
            Contribution {
                id: row.id,
                label: row.label,
                project: row.project.filter(|_| !personal),
                department: row.department.filter(|_| !personal),
                other: row.other,
                change: if valid {
                    change(&row.current, &row.previous)
                } else {
                    None
                },
                current: row.current,
                previous: row.previous,
            }
        })
        .collect();
    groups.sort_by(|a, b| {
        a.other
            .cmp(&b.other)
            .then_with(|| {
                b.change
                    .as_ref()
                    .map(|c| c.delta)
                    .cmp(&a.change.as_ref().map(|c| c.delta))
            })
            .then_with(|| b.current.billable.cmp(&a.current.billable))
            .then_with(|| a.id.cmp(&b.id))
    });
    DailyReport {
        date: calendar.day,
        timezone: calendar.timezone.name().into(),
        from: calendar.start,
        until: calendar.until,
        scope: if personal { "personal" } else { "installation" },
        currency: "USD",
        generated_at: snapshot.captured_at,
        group_by: query.group_by,
        budget: budget(calendar, &series, snapshot.budget),
        allocation_change: allocation_change(current, previous),
        series,
        groups,
        change: change_total,
        latency_p95_ms: snapshot.latency_p95_ms,
        first_byte_p95_ms: snapshot.first_byte_p95_ms,
    }
}
