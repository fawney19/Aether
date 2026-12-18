pub(crate) use aether_admin::observability::stats::parse_bounded_u32;
use aether_admin::observability::stats::AdminStatsTimeRange;
pub(super) use aether_admin::observability::stats::{
    admin_usage_default_days, build_comparison_range, build_time_range_from_days, parse_naive_date,
    parse_nonnegative_usize, parse_tz_offset_minutes, resolve_preset_dates, user_today,
};
use chrono::{Offset, TimeZone, Utc};

pub(crate) fn resolve_admin_usage_time_range(
    query: Option<&str>,
) -> Result<AdminStatsTimeRange, String> {
    if let Some((from, to)) = resolve_precise_time_bounds(query)? {
        return precise_admin_stats_time_range(query, from, to);
    }
    match AdminStatsTimeRange::resolve_optional(query)? {
        Some(time_range) => Ok(time_range),
        None => {
            let tz_offset_minutes = parse_tz_offset_minutes(query)?;
            let default_days = u32::try_from(admin_usage_default_days())
                .ok()
                .filter(|value| *value > 0)
                .unwrap_or(1);
            build_time_range_from_days(default_days, tz_offset_minutes)
        }
    }
}

pub(crate) use crate::api::handlers::shared::time_bounds::resolve_precise_time_bounds;

/// Return the exact range when present, otherwise preserve the legacy stats
/// date/preset behavior.
pub(crate) fn resolve_usage_time_bounds(query: Option<&str>) -> Result<Option<(u64, u64)>, String> {
    if let Some(bounds) = resolve_precise_time_bounds(query)? {
        return Ok(Some(bounds));
    }
    Ok(resolve_admin_usage_time_range(query)?.to_unix_bounds())
}

/// Build the date metadata used by the existing stats response builders for an
/// exact range. The data query still uses the exact UTC bounds; this metadata
/// only supplies the local date labels and offset expected by old clients.
pub(crate) fn precise_admin_stats_time_range(
    query: Option<&str>,
    from: u64,
    to: u64,
) -> Result<AdminStatsTimeRange, String> {
    let timezone_name = query_param_value(query, "timezone");
    let (start_date, end_date, tz_offset_minutes) = if let Some(name) = timezone_name {
        let timezone = name
            .parse::<chrono_tz::Tz>()
            .map_err(|_| "invalid timezone".to_string())?;
        let start = Utc
            .timestamp_opt(
                i64::try_from(from).map_err(|_| "invalid from timestamp")?,
                0,
            )
            .single()
            .ok_or_else(|| "invalid from timestamp".to_string())?
            .with_timezone(&timezone);
        let end = Utc
            .timestamp_opt(
                i64::try_from(to.saturating_sub(1)).map_err(|_| "invalid to timestamp")?,
                0,
            )
            .single()
            .ok_or_else(|| "invalid to timestamp".to_string())?
            .with_timezone(&timezone);
        (
            start.date_naive(),
            end.date_naive(),
            start.offset().fix().local_minus_utc() / 60,
        )
    } else {
        let offset = parse_tz_offset_minutes(query)?;
        let fixed = chrono::FixedOffset::east_opt(offset * 60)
            .ok_or_else(|| "invalid timezone offset".to_string())?;
        let start = Utc
            .timestamp_opt(
                i64::try_from(from).map_err(|_| "invalid from timestamp")?,
                0,
            )
            .single()
            .ok_or_else(|| "invalid from timestamp".to_string())?
            .with_timezone(&fixed);
        let end = Utc
            .timestamp_opt(
                i64::try_from(to.saturating_sub(1)).map_err(|_| "invalid to timestamp")?,
                0,
            )
            .single()
            .ok_or_else(|| "invalid to timestamp".to_string())?
            .with_timezone(&fixed);
        (start.date_naive(), end.date_naive(), offset)
    };

    Ok(AdminStatsTimeRange {
        start_date,
        end_date,
        tz_offset_minutes,
    })
}

fn query_param_value(query: Option<&str>, key: &str) -> Option<String> {
    url::form_urlencoded::parse(query.unwrap_or_default().as_bytes())
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.into_owned())
}

#[cfg(test)]
mod tests;
