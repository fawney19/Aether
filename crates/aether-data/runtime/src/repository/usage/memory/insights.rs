use super::analytics::{
    actor, apply_reporting_allocations, available, decimal_sum, metadata, metrics, usage_started_ms,
};
use super::{InMemoryUsageReadRepository, StoredRequestUsageAudit};
use aether_analytics::{
    Assignment, Breakdown, BudgetChange, Calendar, ChannelRow, ChannelSnapshot, DailyQuery,
    DailySnapshot, Group, Recovery, Scope, Totals, Usd,
};
use aether_data_contracts::{
    repository::{
        candidates::RequestCandidateStatus as Status,
        usage::{UsageAnalyticsAllocation, USAGE_PRICING_AVAILABLE_METADATA_KEY},
    },
    DataLayerError,
};
use chrono::{DateTime, NaiveDate, Utc};
use std::collections::BTreeMap;

#[derive(Debug, Default)]
pub(super) struct Settings {
    budgets: BTreeMap<(NaiveDate, Option<String>), Usd>,
    changes: BTreeMap<String, Vec<(DateTime<Utc>, Assignment)>>,
}

fn owner(scope: &Scope) -> Option<String> {
    match scope {
        Scope::Installation => None,
        Scope::Personal(user) => Some(user.clone()),
    }
}

impl Settings {
    pub(super) fn budget(&mut self, change: &BudgetChange) {
        let key = (change.month, owner(&change.scope));
        if let Some(amount) = change.amount {
            self.budgets.insert(key, amount);
        } else {
            self.budgets.remove(&key);
        }
    }
    pub(super) fn assign(&mut self, change: &Assignment) {
        let items = self.changes.entry(change.api_key_id.clone()).or_default();
        if items.last().is_none_or(|(_, a)| a != change) {
            items.push((Utc::now(), change.clone()));
        }
    }
    fn at(&self, id: Option<&str>, time: DateTime<Utc>) -> Option<&Assignment> {
        self.changes
            .get(id?)?
            .iter()
            .rev()
            .find(|(t, _)| *t <= time)
            .map(|(_, a)| a)
    }
}
fn p95(mut values: Vec<u64>) -> Option<f64> {
    let rank = (values.len().checked_sub(1)?) as f64 * 0.95;
    values.sort_unstable();
    let low = values[rank.floor() as usize] as f64;
    Some(low + (values[rank.ceil() as usize] as f64 - low) * rank.fract())
}

fn moment(row: &StoredRequestUsageAudit) -> Option<DateTime<Utc>> {
    if metadata(row, "analytics_attribution", "record_kind") == Some("session") {
        return None;
    }
    DateTime::from_timestamp_millis(usage_started_ms(row).try_into().ok()?)
}
fn totals(
    rows: &[&StoredRequestUsageAudit],
    keys: &BTreeMap<String, bool>,
    allocations: &BTreeMap<String, UsageAnalyticsAllocation>,
) -> Totals {
    let mut m = metrics(rows, 5000, keys);
    let settled = rows
        .iter()
        .copied()
        .filter(|row| row.billing_status == "settled")
        .collect::<Vec<_>>();
    let priced = settled
        .iter()
        .filter(|row| {
            available(row, USAGE_PRICING_AVAILABLE_METADATA_KEY) && row.billing_cost().is_some()
        })
        .count() as u64;
    let allocated = settled
        .iter()
        .copied()
        .filter(|r| allocations.get(&r.request_id).is_some_and(|a| a.complete))
        .collect::<Vec<_>>();
    // Cache prices can already be known before wallet allocation has completed.
    apply_reporting_allocations(&mut m, &allocated, rows, allocations);
    let money = |v: Option<String>| v.and_then(|s| s.parse().ok());
    Totals {
        requests: m.request_count,
        succeeded: m.successful_request_count,
        failed: m.failed_request_count,
        cancelled: m.cancelled_request_count,
        settled: m.settled_count,
        voided: rows.iter().filter(|r| r.billing_status == "void").count() as u64,
        priced,
        allocated: m.allocation_available_count,
        measured: m.usage_available_count,
        input_tokens: m.input_tokens,
        output_tokens: m.output_tokens,
        total_tokens: m.total_tokens,
        cache_read_tokens: m.cache_read_input_tokens,
        cache_write_tokens: m.cache_creation_input_tokens,
        rated: money(m.rated_amount),
        billable: money(m.billable_amount),
        quota: money(m.quota_covered_amount),
        gift: money(m.wallet_gift_debit_amount),
        recharge: money(m.wallet_recharge_debit_amount),
        overdraft: money(m.wallet_overdraft_amount),
        wallet_consumed: money(m.wallet_consumed_amount),
        wallet_debit: money(m.wallet_debit_amount),
        first_byte_samples: m.first_byte_sample_count,
        first_byte_sum_ms: m.first_byte_sum_ms,
        response_samples: m.latency_sample_count,
        response_sum_ms: m.latency_sum_ms,
        cache_samples: m.cache_pricing_available_count,
        cache_full: money(m.cache_estimated_full_cost_amount),
        cache_read: money(m.cache_read_cost_amount),
        cache_write: money(m.cache_creation_cost_amount),
    }
}

type DayPair<'a> = [Vec<&'a StoredRequestUsageAudit>; 2];

impl InMemoryUsageReadRepository {
    pub(super) fn daily_snapshot(&self, q: &DailyQuery) -> Result<DailySnapshot, DataLayerError> {
        q.validate()
            .map_err(|e| DataLayerError::InvalidInput(e.into()))?;
        let keys = self.analytics_key_flags();
        let rows = self.by_request_id.read().expect("usage");
        let allocations = self.analytics_allocations.read().expect("allocations");
        let users = self.analytics_users.read().expect("users");
        let settings = self.reporting.read().expect("report settings");
        let cal = &q.calendar;
        let subject = owner(&q.scope);
        let mut result = DailySnapshot {
            captured_at: Utc::now(),
            budget: settings.budgets.get(&(cal.month, subject.clone())).copied(),
            ..Default::default()
        };
        let mut days: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut groups: BTreeMap<Option<String>, DayPair<'_>> = BTreeMap::new();
        for row in rows.values() {
            let Some(time) = moment(row) else { continue };
            if time < cal.from || time >= cal.until || (subject.is_some() && row.user_id != subject)
            {
                continue;
            }
            days.entry(time.with_timezone(&cal.timezone).date_naive())
                .or_default()
                .push(row);
            if time < cal.previous {
                continue;
            }
            let assignment = settings.at(row.api_key_id.as_deref(), time);
            let id = match q.group_by {
                Breakdown::Project => assignment.and_then(|a| a.project.clone()),
                Breakdown::Department => assignment.and_then(|a| a.department.clone()),
                Breakdown::Member => actor(row, &keys).map(str::to_owned),
                Breakdown::ApiKey => row.api_key_id.clone(),
                Breakdown::Model => Some(row.model.clone()),
                Breakdown::Provider => row.provider_id.clone(),
            };
            groups.entry(id).or_default()[usize::from(time >= cal.start)].push(row);
        }
        if let Some(day) = days.get(&cal.day) {
            result.latency_p95_ms = p95(day.iter().filter_map(|r| r.response_time_ms).collect());
            result.first_byte_p95_ms =
                p95(day.iter().filter_map(|r| r.first_byte_time_ms).collect());
        }
        let aggregate = |rows: &[&StoredRequestUsageAudit]| totals(rows, &keys, &allocations);
        result.days = days
            .into_iter()
            .map(|(day, items)| (day, aggregate(&items)))
            .collect();
        // Compute each sort key once in ledger units, including the Top 100 boundary.
        let sum = |items: &[&StoredRequestUsageAudit]| {
            decimal_sum(items, StoredRequestUsageAudit::billing_cost)
                .and_then(|v| v.parse::<Usd>().ok())
                .unwrap_or_default()
        };
        let mut ranked: Vec<_> = groups
            .into_iter()
            .map(|(id, pair)| {
                let before = sum(&pair[0]);
                let after = sum(&pair[1]);
                let movement = before
                    .max(after)
                    .difference(before.min(after))
                    .unwrap_or_default();
                let count = pair[0].len() + pair[1].len();
                ((movement, count), id, pair)
            })
            .collect();
        ranked.sort_by_key(|item| std::cmp::Reverse(item.0));
        let mut tail: DayPair<'_> = Default::default();
        for (index, (_, id, [previous, current])) in ranked.into_iter().enumerate() {
            if index >= 100 {
                tail[0].extend(previous);
                tail[1].extend(current);
                continue;
            }
            let row = current.first().or_else(|| previous.first()).unwrap();
            let label = match q.group_by {
                Breakdown::ApiKey => row.api_key_name.clone(),
                Breakdown::Provider if id.is_some() => Some(row.provider_name.clone()),
                Breakdown::Member => users
                    .iter()
                    .find(|u| !u.is_deleted && Some(&u.id) == id.as_ref())
                    .map(|u| u.username.clone()),
                _ => None,
            }
            .or_else(|| id.clone());
            let active = settings
                .at(id.as_deref(), result.captured_at)
                .filter(|_| q.group_by == Breakdown::ApiKey && subject.is_none());
            result.groups.push(Group {
                id,
                label,
                other: false,
                project: active.and_then(|a| a.project.clone()),
                department: active.and_then(|a| a.department.clone()),
                current: aggregate(&current),
                previous: aggregate(&previous),
            });
        }
        if tail.iter().any(|v| !v.is_empty()) {
            result.groups.push(Group {
                other: true,
                current: aggregate(&tail[1]),
                previous: aggregate(&tail[0]),
                ..Default::default()
            });
        }
        Ok(result)
    }
}

#[derive(Default)]
struct Samples {
    row: ChannelRow,
    latencies: Vec<u64>,
    first_bytes: Vec<u64>,
}

impl Samples {
    fn finish(mut self, day: NaiveDate, provider: Option<String>) -> ChannelRow {
        self.row.day = day;
        self.row.provider_id = provider;
        self.row.latency_samples = self.latencies.len() as u64;
        self.row.latency_p95_ms = p95(self.latencies);
        self.row.first_byte_samples = self.first_bytes.len() as u64;
        self.row.first_byte_p95_ms = p95(self.first_bytes);
        self.row
    }
}
impl InMemoryUsageReadRepository {
    pub(super) fn channel_snapshot(
        &self,
        cal: &Calendar,
    ) -> Result<ChannelSnapshot, DataLayerError> {
        let rows = self.by_request_id.read().expect("usage");
        let candidates = self
            .analytics_candidates
            .read()
            .expect("analytics candidates");
        let mut traces: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for candidate in candidates
            .iter()
            .filter(|c| c.status.is_attempted(c.started_at_unix_ms))
        {
            traces
                .entry(&candidate.request_id)
                .or_default()
                .push(candidate);
        }
        let mut days = BTreeMap::<NaiveDate, Samples>::new();
        let mut providers = BTreeMap::<(NaiveDate, Option<String>), Samples>::new();
        let mut recoveries = BTreeMap::new();
        let start = cal.channel_start();
        let mut result = ChannelSnapshot {
            generated_at: Utc::now(),
            ..Default::default()
        };
        for row in rows.values() {
            let Some(when) = moment(row) else {
                continue;
            };
            if when < start || when >= cal.until {
                continue;
            }
            let day = when.with_timezone(&cal.timezone).date_naive();
            let all = days.entry(day).or_default();
            let mut trace = traces.remove(&row.request_id).unwrap_or_default();
            trace.sort_by_key(|c| {
                (
                    c.started_at_unix_ms.unwrap_or(c.created_at_unix_ms),
                    c.candidate_index,
                    c.retry_index,
                    &c.id,
                )
            });
            for c in &trace {
                let provider = providers.entry((day, c.provider_id.clone())).or_default();
                for sample in [&mut *all, provider] {
                    sample.row.attempts += 1;
                    sample.row.attempt_success += u64::from(c.status == Status::Success);
                    sample.row.attempts_failed += u64::from(c.status == Status::Failed);
                    sample.row.rate_limited += u64::from(c.status_code == Some(429));
                    sample.row.upstream_errors +=
                        u64::from(matches!(c.status_code, Some(500..=599)));
                    sample.latencies.extend(c.latency_ms);
                }
            }
            let first = trace.first();
            let recovered_by = trace
                .iter()
                .skip(1)
                .find(|c| c.status == Status::Success)
                .filter(|_| {
                    row.status == "completed" && first.is_some_and(|c| c.status == Status::Failed)
                });
            if day == cal.day {
                if let Some(success) = recovered_by {
                    let pair = (
                        first.and_then(|c| c.provider_id.clone()),
                        success.provider_id.clone(),
                    );
                    *recoveries.entry(pair).or_insert(0_u64) += 1;
                }
            }
            let initial = providers
                .entry((day, first.and_then(|c| c.provider_id.clone())))
                .or_default();
            for sample in [&mut *all, initial] {
                let r = &mut sample.row;
                r.missing_trace += u64::from(first.is_none());
                r.first_attempts += u64::from(first.is_some());
                r.first_success += u64::from(first.is_some_and(|v| v.status == Status::Success));
                r.retried += u64::from(trace.len() > 1);
                r.recovered += u64::from(recovered_by.is_some());
                r.final_success += u64::from(row.status == "completed");
                r.final_failed += u64::from(row.status == "failed");
                r.cancelled += u64::from(row.status == "cancelled");
            }
            let terminal = providers.entry((day, row.provider_id.clone())).or_default();
            if row.provider_id.is_some() {
                terminal.row.label = Some(row.provider_name.clone());
            }
            for sample in [&mut *all, terminal] {
                sample.row.final_requests += 1;
                sample.first_bytes.extend(row.first_byte_time_ms);
                if row.billing_status == "settled"
                    && available(row, USAGE_PRICING_AVAILABLE_METADATA_KEY)
                    && row.actual_total_cost_usd >= 0.0
                {
                    if let Some(cost) = Usd::from_storage(row.actual_total_cost_usd) {
                        sample.row.cost_samples += 1;
                        sample.row.upstream_cost = Usd::checked_sum(
                            [sample.row.upstream_cost.unwrap_or_default(), cost].into_iter(),
                        );
                    }
                }
            }
        }
        let label = |id: &Option<String>| {
            providers
                .get(&(cal.day, id.clone()))
                .and_then(|s| s.row.label.clone())
        };
        result.recoveries = recoveries
            .into_iter()
            .map(|((from_id, to_id), requests)| Recovery {
                from_name: label(&from_id),
                to_name: label(&to_id),
                from_id,
                to_id,
                requests,
            })
            .collect();
        result.summary = days.into_iter().map(|(d, s)| s.finish(d, None)).collect();
        result.providers = providers
            .into_iter()
            .filter(|((day, _), _)| *day >= cal.day.pred_opt().unwrap())
            .map(|((d, p), s)| s.finish(d, p))
            .collect();
        Ok(result)
    }
}
