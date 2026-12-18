use crate::error::SqlxResultExt;
use crate::usage::mapping::numeric::MAX_SUPPORTED_UNIX_SECS;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::DataLayerError;
use chrono::{DateTime, Utc};
use sqlx::Row;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(in crate::usage) struct AggregateRangeSplit {
    pub(in crate::usage) raw_leading: Option<(DateTime<Utc>, DateTime<Utc>)>,
    pub(in crate::usage) aggregate: Option<(DateTime<Utc>, DateTime<Utc>)>,
    pub(in crate::usage) raw_trailing: Option<(DateTime<Utc>, DateTime<Utc>)>,
}

fn dashboard_non_empty_utc_range(
    start_utc: DateTime<Utc>,
    end_utc: DateTime<Utc>,
) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    (start_utc < end_utc).then_some((start_utc, end_utc))
}

pub(in crate::usage) fn dashboard_unix_secs_to_utc(unix_secs: u64) -> DateTime<Utc> {
    DateTime::<Utc>::from_timestamp(unix_secs.min(MAX_SUPPORTED_UNIX_SECS) as i64, 0)
        .expect("clamped unix timestamp should be valid")
}

pub(in crate::usage) fn dashboard_utc_to_unix_secs(value: DateTime<Utc>) -> u64 {
    value.timestamp().max(0) as u64
}

fn dashboard_utc_midnight(value: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::<Utc>::from_naive_utc_and_offset(
        value
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .expect("midnight should be valid"),
        Utc,
    )
}

fn dashboard_next_utc_midnight(value: DateTime<Utc>) -> DateTime<Utc> {
    let midnight = dashboard_utc_midnight(value);
    if value == midnight {
        midnight
    } else {
        midnight + chrono::Duration::days(1)
    }
}

fn dashboard_utc_hour(value: DateTime<Utc>) -> DateTime<Utc> {
    let hour_unix_secs = value.timestamp().div_euclid(3600) * 3600;
    DateTime::<Utc>::from_timestamp(hour_unix_secs, 0).expect("hour-aligned timestamp is valid")
}

fn dashboard_next_utc_hour(value: DateTime<Utc>) -> DateTime<Utc> {
    let hour_utc = dashboard_utc_hour(value);
    if value == hour_utc {
        hour_utc
    } else {
        hour_utc + chrono::Duration::hours(1)
    }
}

pub(in crate::usage) fn split_dashboard_daily_aggregate_range(
    start_utc: DateTime<Utc>,
    end_utc: DateTime<Utc>,
    cutoff_utc: DateTime<Utc>,
) -> AggregateRangeSplit {
    if start_utc >= end_utc {
        return AggregateRangeSplit::default();
    }

    let aggregate_start = dashboard_next_utc_midnight(start_utc);
    let aggregate_end = dashboard_utc_midnight(end_utc).min(cutoff_utc);

    if aggregate_start < aggregate_end {
        let leading_end = aggregate_start.min(end_utc);
        AggregateRangeSplit {
            raw_leading: dashboard_non_empty_utc_range(start_utc, leading_end),
            aggregate: dashboard_non_empty_utc_range(aggregate_start, aggregate_end),
            raw_trailing: dashboard_non_empty_utc_range(aggregate_end, end_utc),
        }
    } else {
        AggregateRangeSplit {
            raw_leading: dashboard_non_empty_utc_range(start_utc, end_utc),
            aggregate: None,
            raw_trailing: None,
        }
    }
}

pub(in crate::usage) fn split_dashboard_hourly_aggregate_range(
    start_utc: DateTime<Utc>,
    end_utc: DateTime<Utc>,
    cutoff_utc: DateTime<Utc>,
) -> AggregateRangeSplit {
    if start_utc >= end_utc {
        return AggregateRangeSplit::default();
    }

    let aggregate_start = dashboard_next_utc_hour(start_utc);
    let aggregate_end = dashboard_utc_hour(end_utc).min(cutoff_utc);

    if aggregate_start < aggregate_end {
        let leading_end = aggregate_start.min(end_utc);
        AggregateRangeSplit {
            raw_leading: dashboard_non_empty_utc_range(start_utc, leading_end),
            aggregate: dashboard_non_empty_utc_range(aggregate_start, aggregate_end),
            raw_trailing: dashboard_non_empty_utc_range(aggregate_end, end_utc),
        }
    } else {
        AggregateRangeSplit {
            raw_leading: dashboard_non_empty_utc_range(start_utc, end_utc),
            aggregate: None,
            raw_trailing: None,
        }
    }
}

pub(in crate::usage) fn dashboard_aggregate_schema_mismatch_message(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    let references_dashboard_aggregate = [
        "stats_summary",
        "stats_daily",
        "stats_user_daily",
        "stats_daily_model_provider",
        "stats_user_daily_model_provider",
        "cutoff_date",
        "effective_input_tokens",
        "total_input_context",
        "response_time_sum_ms",
        "response_time_samples",
    ]
    .iter()
    .any(|pattern| message.contains(pattern));
    if !references_dashboard_aggregate {
        return false;
    }

    message.contains("does not exist")
        || message.contains("unknown column")
        || message.contains("no column named")
        || message.contains("error occurred while decoding column")
        || message.contains("is not compatible with sql type")
        || message.contains("unexpected null")
}

pub(in crate::usage) fn dashboard_should_fallback_to_raw_on_aggregate_error(
    err: &DataLayerError,
) -> bool {
    dashboard_aggregate_schema_mismatch_message(&err.to_string())
}

impl SqlxUsageReadRepository {
    pub(in crate::usage) async fn read_stats_daily_cutoff_date(
        &self,
    ) -> Result<Option<DateTime<Utc>>, DataLayerError> {
        let row = sqlx::query(
            r#"
SELECT cutoff_date
FROM stats_summary
ORDER BY updated_at DESC, created_at DESC
LIMIT 1
"#,
        )
        .fetch_optional(&self.pool)
        .await
        .map_postgres_err()?;

        if let Some(row) = row {
            return row
                .try_get::<DateTime<Utc>, _>("cutoff_date")
                .map(Some)
                .map_postgres_err();
        }

        let row = sqlx::query(
            r#"
SELECT MAX(date) AS latest_date
FROM (
    SELECT MAX(date) AS date
    FROM stats_daily
    WHERE total_requests > 0
       OR is_complete IS TRUE
    UNION ALL
    SELECT MAX(date) AS date
    FROM stats_user_daily
    WHERE total_requests > 0
    UNION ALL
    SELECT MAX(date) AS date
    FROM stats_daily_api_key
    WHERE total_requests > 0
) AS imported_daily_aggregates
"#,
        )
        .fetch_one(&self.pool)
        .await
        .map_postgres_err()?;
        let latest_date = row
            .try_get::<Option<DateTime<Utc>>, _>("latest_date")
            .map_postgres_err()?;
        Ok(latest_date.map(|value| value + chrono::Duration::days(1)))
    }

    pub(in crate::usage) async fn read_stats_hourly_cutoff(
        &self,
    ) -> Result<Option<DateTime<Utc>>, DataLayerError> {
        let row = sqlx::query(
            r#"
SELECT MAX(hour_utc) AS latest_hour
FROM stats_hourly
WHERE is_complete IS TRUE
"#,
        )
        .fetch_one(&self.pool)
        .await
        .map_postgres_err()?;
        let latest_hour = row
            .try_get::<Option<DateTime<Utc>>, _>("latest_hour")
            .map_postgres_err()?;
        Ok(latest_hour.map(|value| value + chrono::Duration::hours(1)))
    }
}
