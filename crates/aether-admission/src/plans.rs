//! Compile request limits, concurrency and spending windows without runtime I/O.
//! Only the gateway supplies entitlement records, the application timezone and the clock.
use crate::usage_policy::{parse_usage_policy_entitlements, UsagePolicyMetric, UsagePolicyWindow};
use chrono::{Datelike, TimeZone, Utc};
use std::collections::BTreeMap;

#[cfg(test)]
mod tests;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct PlanError(pub String);

#[derive(Debug, Clone, Copy)]
pub struct Entitlement<'a> {
    pub id: &'a str,
    pub active: bool,
    pub starts_at_unix_secs: u64,
    pub expires_at_unix_secs: u64,
    pub entitlements_snapshot: &'a serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsagePolicyRequestWindow {
    pub starts_at_unix_secs: u64,
    pub ends_at_unix_secs: u64,
    pub limit_requests: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsagePolicyCostWindow {
    pub window_id: String,
    pub starts_at_unix_secs: u64,
    pub ends_at_unix_secs: u64,
    pub limit_cost_units: u64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct EffectivePlanUsagePolicy {
    pub request_rules: Vec<EffectiveRequestRule>,
    pub cost_rules: Vec<EffectiveCostRule>,
    pub concurrency_limit: Option<u64>,
    pub valid_until_unix_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EffectiveRequestRule {
    pub identity: String,
    pub window: UsagePolicyWindow,
    pub limit: u64,
    pub entitlement_period: Option<(u64, u64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EffectiveCostRule {
    pub identity: String,
    pub window: UsagePolicyWindow,
    pub limit_cost_units: u64,
    pub entitlement_period: Option<(u64, u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeRequestRule {
    pub key: String,
    pub limit: u64,
    pub window_seconds: u64,
    pub retention_seconds: u64,
    pub retry_after: u64,
    pub window: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DurableRequestRule {
    pub window: UsagePolicyRequestWindow,
    pub retry_after: u64,
    pub label: &'static str,
    pub influence_ends_at_unix_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCostRule {
    pub window: UsagePolicyCostWindow,
    pub retry_after: u64,
    pub label: &'static str,
    pub influence_ends_at_unix_secs: u64,
}

pub fn compile_effective_policy<'a>(
    entitlements: impl IntoIterator<Item = Entitlement<'a>>,
    timezone: chrono_tz::Tz,
    now_unix_secs: u64,
) -> Result<EffectivePlanUsagePolicy, PlanError> {
    let mut request_rules = BTreeMap::<String, EffectiveRequestRule>::new();
    let mut cost_rules = BTreeMap::<String, EffectiveCostRule>::new();
    let mut concurrency_limit = None::<u64>;
    let mut valid_until_unix_secs = None::<u64>;

    for entitlement in entitlements {
        if !entitlement.active || entitlement.expires_at_unix_secs <= now_unix_secs {
            continue;
        }
        if entitlement.starts_at_unix_secs > now_unix_secs {
            valid_until_unix_secs = Some(
                valid_until_unix_secs.map_or(entitlement.starts_at_unix_secs, |current| {
                    current.min(entitlement.starts_at_unix_secs)
                }),
            );
            continue;
        }
        valid_until_unix_secs = Some(
            valid_until_unix_secs.map_or(entitlement.expires_at_unix_secs, |current| {
                current.min(entitlement.expires_at_unix_secs)
            }),
        );
        let policies = parse_usage_policy_entitlements(entitlement.entitlements_snapshot)
            .map_err(|error| PlanError(error.to_string()))?;
        for policy in policies {
            for mut rule in policy.rules {
                // Resolve defaults once so the identity, admission and later reservation
                // keep the same clock even if the process configuration changes.
                match &mut rule.window {
                    UsagePolicyWindow::CalendarDay { timezone: name }
                    | UsagePolicyWindow::CalendarWeek { timezone: name, .. }
                    | UsagePolicyWindow::CalendarMonth { timezone: name } => {
                        name.get_or_insert_with(|| timezone.name().to_owned());
                    }
                    _ => {}
                }
                match rule.metric {
                    UsagePolicyMetric::Concurrency => {
                        let limit = rule.request_limit().ok_or_else(|| {
                            PlanError(
                                "validated concurrency usage policy lost its integer limit"
                                    .to_string(),
                            )
                        })?;
                        concurrency_limit =
                            Some(concurrency_limit.map_or(limit, |current| current.min(limit)));
                    }
                    UsagePolicyMetric::RequestCount => {
                        let limit = rule.request_limit().ok_or_else(|| {
                            PlanError(
                                "validated request-count usage policy lost its integer limit"
                                    .to_string(),
                            )
                        })?;
                        let (identity, entitlement_period) = match &rule.window {
                            UsagePolicyWindow::SubscriptionPeriod => (
                                format!("subscription:{}", entitlement.id),
                                Some((
                                    entitlement.starts_at_unix_secs,
                                    entitlement.expires_at_unix_secs,
                                )),
                            ),
                            window => (window_identity(window), None),
                        };
                        let candidate = EffectiveRequestRule {
                            identity: identity.clone(),
                            window: rule.window,
                            limit,
                            entitlement_period,
                        };
                        request_rules
                            .entry(identity)
                            .and_modify(|current| {
                                if candidate.limit < current.limit {
                                    *current = candidate.clone();
                                }
                            })
                            .or_insert(candidate);
                    }
                    UsagePolicyMetric::ActualCostUsd => {
                        let limit_cost_units = rule.cost_limit_units().ok_or_else(|| {
                            PlanError(
                                "validated cost usage policy lost its fixed-point limit"
                                    .to_string(),
                            )
                        })?;
                        let (identity, entitlement_period) = match &rule.window {
                            UsagePolicyWindow::SubscriptionPeriod => (
                                format!("subscription:{}", entitlement.id),
                                Some((
                                    entitlement.starts_at_unix_secs,
                                    entitlement.expires_at_unix_secs,
                                )),
                            ),
                            window => (window_identity(window), None),
                        };
                        let candidate = EffectiveCostRule {
                            identity: identity.clone(),
                            window: rule.window,
                            limit_cost_units,
                            entitlement_period,
                        };
                        cost_rules
                            .entry(identity)
                            .and_modify(|current| {
                                if candidate.limit_cost_units < current.limit_cost_units {
                                    *current = candidate.clone();
                                }
                            })
                            .or_insert(candidate);
                    }
                }
            }
        }
    }

    Ok(EffectivePlanUsagePolicy {
        request_rules: request_rules.into_values().collect(),
        cost_rules: cost_rules.into_values().collect(),
        concurrency_limit,
        valid_until_unix_secs,
    })
}

fn window_identity(window: &UsagePolicyWindow) -> String {
    match window {
        UsagePolicyWindow::Rolling { seconds } => format!("rolling:{seconds}"),
        UsagePolicyWindow::CalendarDay { timezone } => {
            format!("calendar_day:{}", timezone.as_deref().unwrap_or_default())
        }
        UsagePolicyWindow::CalendarWeek {
            timezone,
            week_start,
        } => format!(
            "calendar_week:{}:{week_start}",
            timezone.as_deref().unwrap_or_default()
        ),
        UsagePolicyWindow::CalendarMonth { timezone } => {
            format!("calendar_month:{}", timezone.as_deref().unwrap_or_default())
        }
        UsagePolicyWindow::SubscriptionPeriod => "subscription_period".to_string(),
        UsagePolicyWindow::Concurrent => "concurrent".to_string(),
    }
}

pub fn runtime_request_rule(
    user_id: &str,
    rule: &EffectiveRequestRule,
    now_unix_secs: u64,
) -> Result<RuntimeRequestRule, PlanError> {
    let (bucket, window_seconds, retry_after, window) = match &rule.window {
        UsagePolicyWindow::Rolling { seconds } => (
            "sliding".to_string(),
            *seconds,
            *seconds,
            rolling_label(*seconds),
        ),
        UsagePolicyWindow::CalendarDay { .. }
        | UsagePolicyWindow::CalendarWeek { .. }
        | UsagePolicyWindow::CalendarMonth { .. } => {
            let (start, end, retry, label) =
                usage_window_bounds(&rule.window, rule.entitlement_period, now_unix_secs)?;
            (start.to_string(), end.saturating_sub(start), retry, label)
        }
        UsagePolicyWindow::SubscriptionPeriod => {
            let (starts_at, expires_at) = rule.entitlement_period.ok_or_else(|| {
                PlanError(
                    "subscription period usage policy is missing its entitlement period"
                        .to_string(),
                )
            })?;
            let window_seconds = expires_at.saturating_sub(starts_at).max(1);
            let remaining = expires_at.saturating_sub(now_unix_secs).max(1);
            (
                starts_at.to_string(),
                window_seconds,
                remaining,
                "subscription_period",
            )
        }
        UsagePolicyWindow::Concurrent => {
            return Err(PlanError(
                "concurrent window reached request counter compiler".to_string(),
            ));
        }
    };
    Ok(RuntimeRequestRule {
        key: format!("plan-usage:user:{{{user_id}}}:{}:{bucket}", rule.identity),
        limit: rule.limit,
        window_seconds: window_seconds.max(1),
        retention_seconds: retry_after.max(1),
        retry_after: retry_after.max(1),
        window,
    })
}

pub fn durable_request_rule(
    rule: &EffectiveRequestRule,
    admitted_at_unix_secs: u64,
) -> Result<DurableRequestRule, PlanError> {
    let (starts_at, ends_at, retry_after, label) =
        usage_window_bounds(&rule.window, rule.entitlement_period, admitted_at_unix_secs)?;
    Ok(DurableRequestRule {
        window: UsagePolicyRequestWindow {
            starts_at_unix_secs: starts_at,
            ends_at_unix_secs: ends_at,
            limit_requests: rule.limit,
        },
        retry_after,
        label,
        influence_ends_at_unix_secs: match &rule.window {
            UsagePolicyWindow::Rolling { seconds } => admitted_at_unix_secs
                .saturating_add(*seconds)
                .saturating_add(1),
            _ => ends_at,
        },
    })
}

pub fn runtime_cost_rule(
    rule: &EffectiveCostRule,
    admitted_at_unix_secs: u64,
) -> Result<RuntimeCostRule, PlanError> {
    let (starts_at, ends_at, retry_after, label) =
        usage_window_bounds(&rule.window, rule.entitlement_period, admitted_at_unix_secs)?;
    Ok(RuntimeCostRule {
        window: UsagePolicyCostWindow {
            window_id: format!("{}:{starts_at}", rule.identity),
            starts_at_unix_secs: starts_at,
            ends_at_unix_secs: ends_at,
            limit_cost_units: rule.limit_cost_units,
        },
        retry_after,
        label,
        influence_ends_at_unix_secs: match &rule.window {
            UsagePolicyWindow::Rolling { seconds } => admitted_at_unix_secs
                .saturating_add(*seconds)
                .saturating_add(1),
            _ => ends_at,
        },
    })
}

fn usage_window_bounds(
    window: &UsagePolicyWindow,
    entitlement_period: Option<(u64, u64)>,
    now_unix_secs: u64,
) -> Result<(u64, u64, u64, &'static str), PlanError> {
    match window {
        UsagePolicyWindow::Rolling { seconds } => Ok((
            now_unix_secs.saturating_sub(*seconds),
            now_unix_secs.saturating_add(1),
            *seconds,
            rolling_label(*seconds),
        )),
        UsagePolicyWindow::CalendarDay { timezone } => {
            calendar_bounds(now_unix_secs, timezone.as_deref(), CalendarWindow::Day, 1)
        }
        UsagePolicyWindow::CalendarWeek {
            timezone,
            week_start,
        } => calendar_bounds(
            now_unix_secs,
            timezone.as_deref(),
            CalendarWindow::Week,
            *week_start,
        ),
        UsagePolicyWindow::CalendarMonth { timezone } => {
            calendar_bounds(now_unix_secs, timezone.as_deref(), CalendarWindow::Month, 1)
        }
        UsagePolicyWindow::SubscriptionPeriod => {
            let (starts_at, ends_at) = entitlement_period.ok_or_else(|| {
                PlanError(
                    "subscription period cost policy is missing its entitlement period".to_string(),
                )
            })?;
            Ok((
                starts_at,
                ends_at,
                ends_at.saturating_sub(now_unix_secs).max(1),
                "subscription_period",
            ))
        }
        UsagePolicyWindow::Concurrent => Err(PlanError(
            "concurrent window reached cost policy compiler".to_string(),
        )),
    }
}

fn rolling_label(seconds: u64) -> &'static str {
    match seconds {
        1 => "qps",
        60 => "rpm",
        _ => "rolling",
    }
}

#[derive(Clone, Copy)]
enum CalendarWindow {
    Day,
    Week,
    Month,
}

fn calendar_bounds(
    now_unix_secs: u64,
    timezone: Option<&str>,
    kind: CalendarWindow,
    week_start: u8,
) -> Result<(u64, u64, u64, &'static str), PlanError> {
    let timezone = timezone
        .unwrap_or("Asia/Shanghai")
        .parse::<chrono_tz::Tz>()
        .map_err(|_| PlanError("usage policy contains an invalid timezone".into()))?;
    let now = Utc
        .timestamp_opt(
            i64::try_from(now_unix_secs).map_err(|_| date_overflow())?,
            0,
        )
        .single()
        .ok_or_else(date_overflow)?
        .with_timezone(&timezone);
    let current_date = now.date_naive();
    let (start_date, end_date, label) = match kind {
        CalendarWindow::Day => (
            current_date,
            current_date.succ_opt().ok_or_else(date_overflow)?,
            "calendar_day",
        ),
        CalendarWindow::Week => {
            let current = current_date.weekday().num_days_from_monday() + 1;
            let elapsed = (current + 7 - u32::from(week_start)) % 7;
            let start = current_date
                .checked_sub_days(chrono::Days::new(u64::from(elapsed)))
                .ok_or_else(date_overflow)?;
            (
                start,
                start
                    .checked_add_days(chrono::Days::new(7))
                    .ok_or_else(date_overflow)?,
                "calendar_week",
            )
        }
        CalendarWindow::Month => {
            let start = current_date.with_day(1).ok_or_else(date_overflow)?;
            let (year, month) = if start.month() == 12 {
                (start.year() + 1, 1)
            } else {
                (start.year(), start.month() + 1)
            };
            (
                start,
                chrono::NaiveDate::from_ymd_opt(year, month, 1).ok_or_else(date_overflow)?,
                "calendar_month",
            )
        }
    };
    let start = day_start(timezone, start_date)?;
    let end = day_start(timezone, end_date)?;
    Ok((start, end, end.saturating_sub(now_unix_secs).max(1), label))
}

fn date_overflow() -> PlanError {
    PlanError("usage policy calendar window is out of range".into())
}

fn day_start(timezone: chrono_tz::Tz, date: chrono::NaiveDate) -> Result<u64, PlanError> {
    let start = date.and_hms_opt(0, 0, 0).ok_or_else(date_overflow)?;
    // Some zones advance at midnight or skip a date. Consecutive windows share
    // the same exclusive boundary, including during a repeated hour.
    (0..=1440)
        .find_map(|minute| {
            start
                .checked_add_signed(chrono::Duration::minutes(minute))
                .and_then(|time| timezone.from_local_datetime(&time).earliest())
        })
        .and_then(|value| u64::try_from(value.timestamp()).ok())
        .ok_or_else(date_overflow)
}
