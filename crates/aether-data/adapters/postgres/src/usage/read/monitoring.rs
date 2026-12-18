use super::audits::LIST_USAGE_AUDITS_PREFIX;
use super::windows::{
    dashboard_unix_secs_to_utc, dashboard_utc_to_unix_secs, split_dashboard_daily_aggregate_range,
};
use crate::error::SqlxResultExt;
use crate::usage::mapping::rows::map_usage_row;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    StoredRequestUsageAudit, StoredUsageErrorDistributionRow, StoredUsagePerformancePercentilesRow,
    UsageErrorDistributionQuery, UsageMonitoringErrorCountQuery, UsageMonitoringErrorListQuery,
    UsagePerformancePercentilesQuery,
};
use aether_data_contracts::DataLayerError;
use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use sqlx::postgres::PgRow;
use sqlx::{Postgres, QueryBuilder, Row};
use std::collections::BTreeMap;

fn decode_usage_error_distribution_row(
    row: &PgRow,
) -> Result<StoredUsageErrorDistributionRow, DataLayerError> {
    Ok(StoredUsageErrorDistributionRow {
        date: row.try_get::<String, _>("date").map_postgres_err()?,
        error_category: row
            .try_get::<String, _>("error_category")
            .map_postgres_err()?,
        count: row.try_get::<i64, _>("count").map_postgres_err()?.max(0) as u64,
    })
}

fn absorb_usage_error_distribution_rows(
    target: &mut BTreeMap<(String, String), u64>,
    rows: Vec<StoredUsageErrorDistributionRow>,
) {
    for row in rows {
        let key = (row.date, row.error_category);
        let entry = target.entry(key).or_default();
        *entry = entry.saturating_add(row.count);
    }
}

fn finalize_usage_error_distribution_rows(
    grouped: BTreeMap<(String, String), u64>,
) -> Vec<StoredUsageErrorDistributionRow> {
    let mut items = grouped
        .into_iter()
        .map(
            |((date, error_category), count)| StoredUsageErrorDistributionRow {
                date,
                error_category,
                count,
            },
        )
        .collect::<Vec<_>>();
    items.sort_by(|left, right| {
        left.date
            .cmp(&right.date)
            .then_with(|| right.count.cmp(&left.count))
            .then_with(|| left.error_category.cmp(&right.error_category))
    });
    items
}

fn decode_usage_performance_percentiles_row(
    row: &PgRow,
) -> Result<StoredUsagePerformancePercentilesRow, DataLayerError> {
    Ok(StoredUsagePerformancePercentilesRow {
        date: row.try_get::<String, _>("date").map_postgres_err()?,
        p50_response_time_ms: row
            .try_get::<Option<i64>, _>("p50_response_time_ms")
            .map_postgres_err()?
            .map(|value| value.max(0) as u64),
        p90_response_time_ms: row
            .try_get::<Option<i64>, _>("p90_response_time_ms")
            .map_postgres_err()?
            .map(|value| value.max(0) as u64),
        p99_response_time_ms: row
            .try_get::<Option<i64>, _>("p99_response_time_ms")
            .map_postgres_err()?
            .map(|value| value.max(0) as u64),
        p50_first_byte_time_ms: row
            .try_get::<Option<i64>, _>("p50_first_byte_time_ms")
            .map_postgres_err()?
            .map(|value| value.max(0) as u64),
        p90_first_byte_time_ms: row
            .try_get::<Option<i64>, _>("p90_first_byte_time_ms")
            .map_postgres_err()?
            .map(|value| value.max(0) as u64),
        p99_first_byte_time_ms: row
            .try_get::<Option<i64>, _>("p99_first_byte_time_ms")
            .map_postgres_err()?
            .map(|value| value.max(0) as u64),
    })
}

impl SqlxUsageReadRepository {
    pub async fn count_monitoring_usage_errors(
        &self,
        query: &UsageMonitoringErrorCountQuery,
    ) -> Result<u64, DataLayerError> {
        let row = sqlx::query(
            r#"
SELECT COUNT(*)::BIGINT AS total
FROM "usage"
WHERE "usage".created_at >= TO_TIMESTAMP($1::double precision)
  AND "usage".created_at < TO_TIMESTAMP($2::double precision)
  AND (
    lower(BTRIM(COALESCE("usage".status, ''))) IN ('failed', 'error')
    OR ("usage".error_category IS NOT NULL AND BTRIM("usage".error_category) <> '')
    OR (
      BTRIM(COALESCE("usage".status, '')) = ''
      AND (
        COALESCE("usage".status_code, 0) >= 400
        OR ("usage".error_message IS NOT NULL AND BTRIM("usage".error_message) <> '')
      )
    )
  )
"#,
        )
        .bind(query.created_from_unix_secs as f64)
        .bind(query.created_until_unix_secs as f64)
        .fetch_one(&self.pool)
        .await
        .map_postgres_err()?;

        Ok(row.try_get::<i64, _>("total").map_postgres_err()?.max(0) as u64)
    }

    pub async fn list_monitoring_usage_errors(
        &self,
        query: &UsageMonitoringErrorListQuery,
    ) -> Result<Vec<StoredRequestUsageAudit>, DataLayerError> {
        let mut builder = QueryBuilder::<Postgres>::new(LIST_USAGE_AUDITS_PREFIX);
        builder.push(
            r#"
WHERE "usage".created_at >= TO_TIMESTAMP(
"#,
        );
        builder
            .push_bind(query.created_from_unix_secs as f64)
            .push(
                r#"::double precision)
  AND "usage".created_at < TO_TIMESTAMP(
"#,
            )
            .push_bind(query.created_until_unix_secs as f64)
            .push(
                r#"::double precision)
  AND (
    lower(BTRIM(COALESCE("usage".status, ''))) IN ('failed', 'error')
    OR ("usage".error_category IS NOT NULL AND BTRIM("usage".error_category) <> '')
    OR (
      BTRIM(COALESCE("usage".status, '')) = ''
      AND (
        COALESCE("usage".status_code, 0) >= 400
        OR ("usage".error_message IS NOT NULL AND BTRIM("usage".error_message) <> '')
      )
    )
  )
ORDER BY "usage".created_at DESC, "usage".id ASC
"#,
            );
        if let Some(limit) = query.limit {
            builder.push(" LIMIT ").push_bind(limit as i64);
        }

        let mut rows = builder.build().fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(map_usage_row(&row, false)?);
        }
        Ok(items)
    }

    async fn summarize_usage_error_distribution_raw(
        &self,
        query: &UsageErrorDistributionQuery,
    ) -> Result<Vec<StoredUsageErrorDistributionRow>, DataLayerError> {
        let mut builder = QueryBuilder::<Postgres>::new(
            r#"
SELECT
  TO_CHAR(
    date_trunc('day', "usage".created_at + (
      "#,
        );
        builder.push_bind(query.tz_offset_minutes);
        builder.push(
            r#"::integer * INTERVAL '1 minute'
    )),
    'YYYY-MM-DD'
  ) AS date,
  "usage".error_category AS error_category,
  COUNT(*)::BIGINT AS count
FROM "usage"
WHERE "usage".created_at >= TO_TIMESTAMP("#,
        );
        builder.push_bind(query.created_from_unix_secs as f64);
        builder.push(
            r#"::double precision)
  AND "usage".created_at < TO_TIMESTAMP("#,
        );
        builder.push_bind(query.created_until_unix_secs as f64);
        builder.push(
            r#"::double precision)
  AND "usage".error_category IS NOT NULL
  AND BTRIM("usage".error_category) <> ''
GROUP BY date, "usage".error_category
ORDER BY date ASC, count DESC, "usage".error_category ASC
"#,
        );

        let mut rows = builder.build().fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(decode_usage_error_distribution_row(&row)?);
        }
        Ok(items)
    }

    pub(in crate::usage) async fn summarize_usage_error_distribution_from_daily_aggregates(
        &self,
        start_day_utc: DateTime<Utc>,
        end_day_utc: DateTime<Utc>,
    ) -> Result<Vec<StoredUsageErrorDistributionRow>, DataLayerError> {
        if start_day_utc >= end_day_utc {
            return Ok(Vec::new());
        }

        let mut rows = sqlx::query(
            r#"
SELECT
  TO_CHAR(date, 'YYYY-MM-DD') AS date,
  error_category,
  COALESCE(SUM(count), 0)::BIGINT AS count
FROM stats_daily_error
WHERE date >= $1
  AND date < $2
GROUP BY date, error_category
ORDER BY date ASC, count DESC, error_category ASC
"#,
        )
        .bind(start_day_utc)
        .bind(end_day_utc)
        .fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(decode_usage_error_distribution_row(&row)?);
        }
        Ok(items)
    }

    pub async fn summarize_usage_error_distribution(
        &self,
        query: &UsageErrorDistributionQuery,
    ) -> Result<Vec<StoredUsageErrorDistributionRow>, DataLayerError> {
        if query.tz_offset_minutes != 0 {
            return self.summarize_usage_error_distribution_raw(query).await;
        }
        let Some(cutoff_utc) = self.read_stats_daily_cutoff_date().await? else {
            return self.summarize_usage_error_distribution_raw(query).await;
        };

        let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
        let end_utc = dashboard_unix_secs_to_utc(query.created_until_unix_secs);
        let split = split_dashboard_daily_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self.summarize_usage_error_distribution_raw(query).await;
        };

        let mut grouped = BTreeMap::<(String, String), u64>::new();
        if let Some((raw_start, raw_end)) = split.raw_leading {
            absorb_usage_error_distribution_rows(
                &mut grouped,
                self.summarize_usage_error_distribution_raw(&UsageErrorDistributionQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                    tz_offset_minutes: 0,
                })
                .await?,
            );
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            absorb_usage_error_distribution_rows(
                &mut grouped,
                self.summarize_usage_error_distribution_from_daily_aggregates(
                    aggregate_start,
                    aggregate_end,
                )
                .await?,
            );
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            absorb_usage_error_distribution_rows(
                &mut grouped,
                self.summarize_usage_error_distribution_raw(&UsageErrorDistributionQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                    tz_offset_minutes: 0,
                })
                .await?,
            );
        }

        Ok(finalize_usage_error_distribution_rows(grouped))
    }

    async fn summarize_usage_performance_percentiles_raw(
        &self,
        query: &UsagePerformancePercentilesQuery,
    ) -> Result<Vec<StoredUsagePerformancePercentilesRow>, DataLayerError> {
        let mut builder = QueryBuilder::<Postgres>::new(
            r#"
WITH filtered_usage AS (
  SELECT
    TO_CHAR(
      date_trunc('day', "usage".created_at + (
        "#,
        );
        builder.push_bind(query.tz_offset_minutes);
        builder.push(
            r#"::integer * INTERVAL '1 minute'
      )),
      'YYYY-MM-DD'
    ) AS date,
    "usage".response_time_ms AS response_time_ms,
    "usage".first_byte_time_ms AS first_byte_time_ms
  FROM "usage"
  WHERE "usage".created_at >= TO_TIMESTAMP("#,
        );
        builder.push_bind(query.created_from_unix_secs as f64);
        builder.push(
            r#"::double precision)
    AND "usage".created_at < TO_TIMESTAMP("#,
        );
        builder.push_bind(query.created_until_unix_secs as f64);
        builder.push(
            r#"::double precision)
    AND "usage".status = 'completed'
)
SELECT
  date,
  CASE
    WHEN COUNT(response_time_ms) >= 10
    THEN FLOOR(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY response_time_ms))::BIGINT
    ELSE NULL
  END AS p50_response_time_ms,
  CASE
    WHEN COUNT(response_time_ms) >= 10
    THEN FLOOR(PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY response_time_ms))::BIGINT
    ELSE NULL
  END AS p90_response_time_ms,
  CASE
    WHEN COUNT(response_time_ms) >= 10
    THEN FLOOR(PERCENTILE_CONT(0.99) WITHIN GROUP (ORDER BY response_time_ms))::BIGINT
    ELSE NULL
  END AS p99_response_time_ms,
  CASE
    WHEN COUNT(first_byte_time_ms) >= 10
    THEN FLOOR(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY first_byte_time_ms))::BIGINT
    ELSE NULL
  END AS p50_first_byte_time_ms,
  CASE
    WHEN COUNT(first_byte_time_ms) >= 10
    THEN FLOOR(PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY first_byte_time_ms))::BIGINT
    ELSE NULL
  END AS p90_first_byte_time_ms,
  CASE
    WHEN COUNT(first_byte_time_ms) >= 10
    THEN FLOOR(PERCENTILE_CONT(0.99) WITHIN GROUP (ORDER BY first_byte_time_ms))::BIGINT
    ELSE NULL
  END AS p99_first_byte_time_ms
FROM filtered_usage
GROUP BY date
ORDER BY date ASC
"#,
        );

        let mut rows = builder.build().fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(decode_usage_performance_percentiles_row(&row)?);
        }
        Ok(items)
    }

    pub(in crate::usage) async fn summarize_usage_performance_percentiles_from_daily_aggregates(
        &self,
        start_day_utc: DateTime<Utc>,
        end_day_utc: DateTime<Utc>,
    ) -> Result<Vec<StoredUsagePerformancePercentilesRow>, DataLayerError> {
        if start_day_utc >= end_day_utc {
            return Ok(Vec::new());
        }

        let mut rows = sqlx::query(
            r#"
SELECT
  TO_CHAR(date, 'YYYY-MM-DD') AS date,
  CASE
    WHEN p50_response_time_ms IS NOT NULL THEN GREATEST(p50_response_time_ms, 0)::BIGINT
    ELSE NULL
  END AS p50_response_time_ms,
  CASE
    WHEN p90_response_time_ms IS NOT NULL THEN GREATEST(p90_response_time_ms, 0)::BIGINT
    ELSE NULL
  END AS p90_response_time_ms,
  CASE
    WHEN p99_response_time_ms IS NOT NULL THEN GREATEST(p99_response_time_ms, 0)::BIGINT
    ELSE NULL
  END AS p99_response_time_ms,
  CASE
    WHEN p50_first_byte_time_ms IS NOT NULL THEN GREATEST(p50_first_byte_time_ms, 0)::BIGINT
    ELSE NULL
  END AS p50_first_byte_time_ms,
  CASE
    WHEN p90_first_byte_time_ms IS NOT NULL THEN GREATEST(p90_first_byte_time_ms, 0)::BIGINT
    ELSE NULL
  END AS p90_first_byte_time_ms,
  CASE
    WHEN p99_first_byte_time_ms IS NOT NULL THEN GREATEST(p99_first_byte_time_ms, 0)::BIGINT
    ELSE NULL
  END AS p99_first_byte_time_ms
FROM stats_daily
WHERE date >= $1
  AND date < $2
ORDER BY date ASC
"#,
        )
        .bind(start_day_utc)
        .bind(end_day_utc)
        .fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(decode_usage_performance_percentiles_row(&row)?);
        }
        Ok(items)
    }

    pub async fn summarize_usage_performance_percentiles(
        &self,
        query: &UsagePerformancePercentilesQuery,
    ) -> Result<Vec<StoredUsagePerformancePercentilesRow>, DataLayerError> {
        if query.tz_offset_minutes != 0 {
            return self
                .summarize_usage_performance_percentiles_raw(query)
                .await;
        }
        let Some(cutoff_utc) = self.read_stats_daily_cutoff_date().await? else {
            return self
                .summarize_usage_performance_percentiles_raw(query)
                .await;
        };

        let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
        let end_utc = dashboard_unix_secs_to_utc(query.created_until_unix_secs);
        let split = split_dashboard_daily_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self
                .summarize_usage_performance_percentiles_raw(query)
                .await;
        };

        let mut items = Vec::new();
        if let Some((raw_start, raw_end)) = split.raw_leading {
            items.extend(
                self.summarize_usage_performance_percentiles_raw(
                    &UsagePerformancePercentilesQuery {
                        created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                        created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                        tz_offset_minutes: 0,
                    },
                )
                .await?,
            );
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            items.extend(
                self.summarize_usage_performance_percentiles_from_daily_aggregates(
                    aggregate_start,
                    aggregate_end,
                )
                .await?,
            );
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            items.extend(
                self.summarize_usage_performance_percentiles_raw(
                    &UsagePerformancePercentilesQuery {
                        created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                        created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                        tz_offset_minutes: 0,
                    },
                )
                .await?,
            );
        }
        items.sort_by(|left, right| left.date.cmp(&right.date));
        Ok(items)
    }
}
