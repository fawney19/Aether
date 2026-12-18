use super::query_param_value;
use chrono::DateTime;

/// Resolve an exact UTC range supplied by the shared range picker.
///
/// The older stats handlers use `start_date`/`end_date` and fixed offsets. Keep
/// that parser intact and only opt into this path when both RFC 3339 endpoints
/// are present, so existing callers retain their behavior.
pub(crate) fn resolve_precise_time_bounds(
    query: Option<&str>,
) -> Result<Option<(u64, u64)>, String> {
    let entries =
        url::form_urlencoded::parse(query.unwrap_or_default().as_bytes()).collect::<Vec<_>>();
    let from = entries
        .iter()
        .filter(|(key, _)| key == "from")
        .collect::<Vec<_>>();
    let to = entries
        .iter()
        .filter(|(key, _)| key == "to")
        .collect::<Vec<_>>();
    if from.is_empty() && to.is_empty() {
        return Ok(None);
    }
    if from.len() != 1 || to.len() != 1 {
        return Err("from and to must each be provided once".into());
    }
    if entries
        .iter()
        .any(|(key, _)| matches!(key.as_ref(), "start_date" | "end_date" | "preset" | "days"))
    {
        return Err("precise from/to cannot be combined with date presets".into());
    }
    if let Some(zone) = query_param_value(query, "timezone") {
        zone.parse::<chrono_tz::Tz>()
            .map_err(|_| "invalid timezone".to_string())?;
    }
    let parse = |value: &str| -> Result<u64, String> {
        let value = DateTime::parse_from_rfc3339(value)
            .map_err(|_| "from/to must be RFC 3339 timestamps".to_string())?;
        if value.timestamp_subsec_nanos() != 0 {
            return Err("request records support second-aligned ranges".into());
        }
        u64::try_from(value.timestamp()).map_err(|_| "from/to must not precede Unix epoch".into())
    };
    let bounds = (parse(&from[0].1)?, parse(&to[0].1)?);
    if bounds.0 >= bounds.1 || bounds.1 - bounds.0 > 366 * 86_400 {
        return Err("from/to must define a nonempty range of at most 366 days".into());
    }
    Ok(Some(bounds))
}
