use super::cost::absorb_usage_cost_savings_summary;
use super::windows::{
    dashboard_should_fallback_to_raw_on_aggregate_error, dashboard_unix_secs_to_utc,
    dashboard_utc_to_unix_secs, split_dashboard_daily_aggregate_range,
    split_dashboard_hourly_aggregate_range,
};
use crate::error::SqlxResultExt;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    StoredUsageCostSavingsSummary, StoredUsageDashboardDailyBreakdownRow,
    StoredUsageDashboardProviderCount, StoredUsageDashboardStatsSummary,
    StoredUsageDashboardSummary, UsageDashboardDailyBreakdownQuery,
    UsageDashboardProviderCountsQuery, UsageDashboardSummaryQuery,
};
use aether_data_contracts::DataLayerError;
use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use sqlx::postgres::PgRow;
use sqlx::{Postgres, QueryBuilder, Row};
use std::collections::BTreeMap;

fn absorb_dashboard_summary(
    target: &mut StoredUsageDashboardSummary,
    part: &StoredUsageDashboardSummary,
) {
    target.total_requests = target.total_requests.saturating_add(part.total_requests);
    target.input_tokens = target.input_tokens.saturating_add(part.input_tokens);
    target.effective_input_tokens = target
        .effective_input_tokens
        .saturating_add(part.effective_input_tokens);
    target.output_tokens = target.output_tokens.saturating_add(part.output_tokens);
    target.total_tokens = target.total_tokens.saturating_add(part.total_tokens);
    target.cache_creation_tokens = target
        .cache_creation_tokens
        .saturating_add(part.cache_creation_tokens);
    target.cache_read_tokens = target
        .cache_read_tokens
        .saturating_add(part.cache_read_tokens);
    target.total_input_context = target
        .total_input_context
        .saturating_add(part.total_input_context);
    target.cache_creation_cost_usd += part.cache_creation_cost_usd;
    target.cache_read_cost_usd += part.cache_read_cost_usd;
    target.total_cost_usd += part.total_cost_usd;
    target.actual_total_cost_usd += part.actual_total_cost_usd;
    target.error_requests = target.error_requests.saturating_add(part.error_requests);
    target.response_time_sum_ms += part.response_time_sum_ms;
    target.response_time_samples = target
        .response_time_samples
        .saturating_add(part.response_time_samples);
}

fn absorb_dashboard_stats_summary(
    target: &mut StoredUsageDashboardStatsSummary,
    part: StoredUsageDashboardStatsSummary,
) {
    absorb_dashboard_summary(&mut target.usage, &part.usage);
    absorb_usage_cost_savings_summary(&mut target.cost_savings, part.cost_savings);
}

fn absorb_dashboard_provider_counts(
    target: &mut BTreeMap<String, u64>,
    rows: Vec<StoredUsageDashboardProviderCount>,
) {
    for row in rows {
        let entry = target.entry(row.provider_name).or_default();
        *entry = entry.saturating_add(row.request_count);
    }
}

fn finalize_dashboard_provider_counts(
    grouped: BTreeMap<String, u64>,
) -> Vec<StoredUsageDashboardProviderCount> {
    let mut items = grouped
        .into_iter()
        .map(
            |(provider_name, request_count)| StoredUsageDashboardProviderCount {
                provider_name,
                request_count,
            },
        )
        .collect::<Vec<_>>();
    items.sort_by(|left, right| {
        right
            .request_count
            .cmp(&left.request_count)
            .then_with(|| left.provider_name.cmp(&right.provider_name))
    });
    items
}

fn decode_dashboard_summary_row(
    row: &PgRow,
) -> Result<StoredUsageDashboardSummary, DataLayerError> {
    Ok(StoredUsageDashboardSummary {
        total_requests: row
            .try_get::<i64, _>("total_requests")
            .map_postgres_err()?
            .max(0) as u64,
        input_tokens: row
            .try_get::<i64, _>("input_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        effective_input_tokens: row
            .try_get::<i64, _>("effective_input_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        output_tokens: row
            .try_get::<i64, _>("output_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        total_tokens: row
            .try_get::<i64, _>("total_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        cache_creation_tokens: row
            .try_get::<i64, _>("cache_creation_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        cache_read_tokens: row
            .try_get::<i64, _>("cache_read_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        total_input_context: row
            .try_get::<i64, _>("total_input_context")
            .map_postgres_err()?
            .max(0) as u64,
        cache_creation_cost_usd: row
            .try_get::<f64, _>("cache_creation_cost_usd")
            .map_postgres_err()?,
        cache_read_cost_usd: row
            .try_get::<f64, _>("cache_read_cost_usd")
            .map_postgres_err()?,
        total_cost_usd: row.try_get::<f64, _>("total_cost_usd").map_postgres_err()?,
        actual_total_cost_usd: row
            .try_get::<f64, _>("actual_total_cost_usd")
            .map_postgres_err()?,
        error_requests: row
            .try_get::<i64, _>("error_requests")
            .map_postgres_err()?
            .max(0) as u64,
        response_time_sum_ms: row
            .try_get::<f64, _>("response_time_sum_ms")
            .map_postgres_err()?,
        response_time_samples: row
            .try_get::<i64, _>("response_time_samples")
            .map_postgres_err()?
            .max(0) as u64,
    })
}

fn finalize_dashboard_daily_breakdown_rows(
    mut items: Vec<StoredUsageDashboardDailyBreakdownRow>,
) -> Vec<StoredUsageDashboardDailyBreakdownRow> {
    items.sort_by(|left, right| {
        left.date
            .cmp(&right.date)
            .then_with(|| {
                right
                    .total_cost_usd
                    .partial_cmp(&left.total_cost_usd)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| left.model.cmp(&right.model))
            .then_with(|| left.provider.cmp(&right.provider))
    });
    items
}

fn decode_dashboard_daily_breakdown_row(
    row: &PgRow,
) -> Result<StoredUsageDashboardDailyBreakdownRow, DataLayerError> {
    Ok(StoredUsageDashboardDailyBreakdownRow {
        date: row.try_get::<String, _>("date").map_postgres_err()?,
        model: row.try_get::<String, _>("model").map_postgres_err()?,
        provider: row.try_get::<String, _>("provider").map_postgres_err()?,
        requests: row.try_get::<i64, _>("requests").map_postgres_err()?.max(0) as u64,
        total_tokens: row
            .try_get::<i64, _>("total_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        total_cost_usd: row.try_get::<f64, _>("total_cost_usd").map_postgres_err()?,
        response_time_sum_ms: row
            .try_get::<f64, _>("response_time_sum_ms")
            .map_postgres_err()?,
        response_time_samples: row
            .try_get::<i64, _>("response_time_samples")
            .map_postgres_err()?
            .max(0) as u64,
    })
}

impl SqlxUsageReadRepository {
    async fn summarize_dashboard_usage_from_daily_aggregates(
        &self,
        start_day_utc: DateTime<Utc>,
        end_day_utc: DateTime<Utc>,
        user_id: Option<&str>,
    ) -> Result<StoredUsageDashboardSummary, DataLayerError> {
        if start_day_utc >= end_day_utc {
            return Ok(StoredUsageDashboardSummary::default());
        }

        let row = if let Some(user_id) = user_id {
            sqlx::query(
                r#"
SELECT
  COALESCE(SUM(total_requests), 0)::BIGINT AS total_requests,
  COALESCE(SUM(input_tokens), 0)::BIGINT AS input_tokens,
  COALESCE(SUM(
    CASE
      WHEN effective_input_tokens = 0 AND total_input_context = 0 AND input_tokens > 0
      THEN input_tokens
      ELSE effective_input_tokens
    END
  ), 0)::BIGINT AS effective_input_tokens,
  COALESCE(SUM(output_tokens), 0)::BIGINT AS output_tokens,
  COALESCE(SUM(
    CASE
      WHEN effective_input_tokens = 0 AND total_input_context = 0 AND input_tokens > 0
      THEN input_tokens
      ELSE effective_input_tokens
    END
    + output_tokens + cache_creation_tokens + cache_read_tokens
  ), 0)::BIGINT AS total_tokens,
  COALESCE(SUM(cache_creation_tokens), 0)::BIGINT AS cache_creation_tokens,
  COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  COALESCE(SUM(total_input_context), 0)::BIGINT AS total_input_context,
  COALESCE(SUM(cache_creation_cost), 0)::DOUBLE PRECISION AS cache_creation_cost_usd,
  COALESCE(SUM(cache_read_cost), 0)::DOUBLE PRECISION AS cache_read_cost_usd,
  COALESCE(SUM(total_cost), 0)::DOUBLE PRECISION AS total_cost_usd,
  COALESCE(SUM(actual_total_cost), 0)::DOUBLE PRECISION AS actual_total_cost_usd,
  COALESCE(SUM(error_requests), 0)::BIGINT AS error_requests,
  COALESCE(SUM(response_time_sum_ms), 0)::DOUBLE PRECISION AS response_time_sum_ms,
  COALESCE(SUM(response_time_samples), 0)::BIGINT AS response_time_samples
FROM stats_user_daily
WHERE user_id = $1
  AND date >= $2
  AND date < $3
"#,
            )
            .bind(user_id)
            .bind(start_day_utc)
            .bind(end_day_utc)
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?
        } else {
            sqlx::query(
                r#"
SELECT
  COALESCE(SUM(total_requests), 0)::BIGINT AS total_requests,
  COALESCE(SUM(input_tokens), 0)::BIGINT AS input_tokens,
  COALESCE(SUM(
    CASE
      WHEN effective_input_tokens = 0 AND total_input_context = 0 AND input_tokens > 0
      THEN input_tokens
      ELSE effective_input_tokens
    END
  ), 0)::BIGINT AS effective_input_tokens,
  COALESCE(SUM(output_tokens), 0)::BIGINT AS output_tokens,
  COALESCE(SUM(
    CASE
      WHEN effective_input_tokens = 0 AND total_input_context = 0 AND input_tokens > 0
      THEN input_tokens
      ELSE effective_input_tokens
    END
    + output_tokens + cache_creation_tokens + cache_read_tokens
  ), 0)::BIGINT AS total_tokens,
  COALESCE(SUM(cache_creation_tokens), 0)::BIGINT AS cache_creation_tokens,
  COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  COALESCE(SUM(total_input_context), 0)::BIGINT AS total_input_context,
  COALESCE(SUM(cache_creation_cost), 0)::DOUBLE PRECISION AS cache_creation_cost_usd,
  COALESCE(SUM(cache_read_cost), 0)::DOUBLE PRECISION AS cache_read_cost_usd,
  COALESCE(SUM(total_cost), 0)::DOUBLE PRECISION AS total_cost_usd,
  COALESCE(SUM(actual_total_cost), 0)::DOUBLE PRECISION AS actual_total_cost_usd,
  COALESCE(SUM(error_requests), 0)::BIGINT AS error_requests,
  COALESCE(SUM(response_time_sum_ms), 0)::DOUBLE PRECISION AS response_time_sum_ms,
  COALESCE(SUM(response_time_samples), 0)::BIGINT AS response_time_samples
FROM stats_daily
WHERE date >= $1
  AND date < $2
"#,
            )
            .bind(start_day_utc)
            .bind(end_day_utc)
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?
        };

        decode_dashboard_summary_row(&row)
    }

    pub(in crate::usage) async fn list_dashboard_daily_breakdown_from_daily_totals(
        &self,
        start_day_utc: DateTime<Utc>,
        end_day_utc: DateTime<Utc>,
        user_id: Option<&str>,
    ) -> Result<Vec<StoredUsageDashboardDailyBreakdownRow>, DataLayerError> {
        if start_day_utc >= end_day_utc {
            return Ok(Vec::new());
        }

        let sql = if user_id.is_some() {
            r#"
SELECT
  TO_CHAR(date, 'YYYY-MM-DD') AS date,
  'aggregate'::TEXT AS model,
  'aggregate'::TEXT AS provider,
  COALESCE(SUM(total_requests), 0)::BIGINT AS requests,
  COALESCE(SUM(input_tokens + output_tokens + cache_creation_tokens + cache_read_tokens), 0)::BIGINT AS total_tokens,
  COALESCE(SUM(total_cost), 0)::DOUBLE PRECISION AS total_cost_usd,
  0::DOUBLE PRECISION AS response_time_sum_ms,
  0::BIGINT AS response_time_samples
FROM stats_user_daily
WHERE user_id = $1
  AND date >= $2
  AND date < $3
  AND total_requests > 0
GROUP BY date
ORDER BY date ASC
"#
        } else {
            r#"
SELECT
  TO_CHAR(date, 'YYYY-MM-DD') AS date,
  'aggregate'::TEXT AS model,
  'aggregate'::TEXT AS provider,
  COALESCE(SUM(total_requests), 0)::BIGINT AS requests,
  COALESCE(SUM(input_tokens + output_tokens + cache_creation_tokens + cache_read_tokens), 0)::BIGINT AS total_tokens,
  COALESCE(SUM(total_cost), 0)::DOUBLE PRECISION AS total_cost_usd,
  0::DOUBLE PRECISION AS response_time_sum_ms,
  0::BIGINT AS response_time_samples
FROM stats_daily
WHERE date >= $1
  AND date < $2
  AND total_requests > 0
GROUP BY date
ORDER BY date ASC
"#
        };

        let mut rows = if let Some(user_id) = user_id {
            sqlx::query(sql)
                .bind(user_id)
                .bind(start_day_utc)
                .bind(end_day_utc)
                .fetch(&self.pool)
        } else {
            sqlx::query(sql)
                .bind(start_day_utc)
                .bind(end_day_utc)
                .fetch(&self.pool)
        };

        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(decode_dashboard_daily_breakdown_row(&row)?);
        }
        Ok(items)
    }

    pub(in crate::usage) async fn summarize_dashboard_stats_raw(
        &self,
        created_from_unix_secs: u64,
        created_until_unix_secs: u64,
        user_id: Option<&str>,
    ) -> Result<StoredUsageDashboardStatsSummary, DataLayerError> {
        if created_from_unix_secs >= created_until_unix_secs {
            return Ok(StoredUsageDashboardStatsSummary::default());
        }

        let mut builder = QueryBuilder::<Postgres>::new(
            r#"
SELECT
  COUNT(*) FILTER (WHERE "usage".dashboard_eligible)::BIGINT AS total_requests,
  COALESCE(
    SUM("usage".input_tokens)
      FILTER (WHERE "usage".dashboard_eligible),
    0
  )::BIGINT AS input_tokens,
  COALESCE(SUM("usage".effective_input_tokens)
    FILTER (WHERE "usage".dashboard_eligible), 0)::BIGINT AS effective_input_tokens,
  COALESCE(
    SUM("usage".output_tokens)
      FILTER (WHERE "usage".dashboard_eligible),
    0
  )::BIGINT AS output_tokens,
  COALESCE(SUM("usage".total_tokens)
    FILTER (WHERE "usage".dashboard_eligible), 0)::BIGINT AS total_tokens,
  COALESCE(SUM("usage".cache_creation_input_tokens)
    FILTER (WHERE "usage".dashboard_eligible), 0)::BIGINT AS cache_creation_tokens,
  COALESCE(
    SUM("usage".cache_read_input_tokens)
      FILTER (WHERE "usage".dashboard_eligible),
    0
  )::BIGINT AS cache_read_tokens,
  COALESCE(SUM("usage".total_input_context)
    FILTER (WHERE "usage".dashboard_eligible), 0)::BIGINT AS total_input_context,
  COALESCE(
    SUM(COALESCE(CAST("usage".cache_creation_cost_usd AS DOUBLE PRECISION), 0))
      FILTER (WHERE "usage".dashboard_eligible),
    0
  )
    AS cache_creation_cost_usd,
  COALESCE(
    SUM(COALESCE(CAST("usage".cache_read_cost_usd AS DOUBLE PRECISION), 0))
      FILTER (WHERE "usage".dashboard_eligible),
    0
  )
    AS cache_read_cost_usd,
  COALESCE(
    SUM(COALESCE(CAST("usage".total_cost_usd AS DOUBLE PRECISION), 0))
      FILTER (WHERE "usage".dashboard_eligible),
    0
  )
    AS total_cost_usd,
  COALESCE(
    SUM(COALESCE(CAST("usage".actual_total_cost_usd AS DOUBLE PRECISION), 0))
      FILTER (WHERE "usage".dashboard_eligible),
    0
  )
    AS actual_total_cost_usd,
  COALESCE(SUM(
    CASE
      WHEN COALESCE("usage".status_code, 0) >= 400
           OR lower(COALESCE("usage".status, '')) = 'failed'
      THEN 1
      ELSE 0
    END
  ) FILTER (WHERE "usage".dashboard_eligible), 0)::BIGINT AS error_requests,
  COALESCE(SUM(
    CASE
      WHEN "usage".response_time_ms IS NOT NULL
      THEN GREATEST(COALESCE("usage".response_time_ms, 0), 0)::DOUBLE PRECISION
      ELSE 0
    END
  ) FILTER (WHERE "usage".dashboard_eligible), 0) AS response_time_sum_ms,
  COALESCE(SUM(
    CASE
      WHEN "usage".response_time_ms IS NOT NULL THEN 1
      ELSE 0
    END
  ) FILTER (WHERE "usage".dashboard_eligible), 0)::BIGINT AS response_time_samples,
  COALESCE(SUM(GREATEST(COALESCE("usage".cache_read_input_tokens, 0), 0)), 0)::BIGINT
    AS savings_cache_read_tokens,
  COALESCE(SUM(COALESCE(CAST("usage".cache_read_cost_usd AS DOUBLE PRECISION), 0)), 0)
    AS savings_cache_read_cost_usd,
  COALESCE(SUM(COALESCE(CAST("usage".cache_creation_cost_usd AS DOUBLE PRECISION), 0)), 0)
    AS savings_cache_creation_cost_usd,
  COALESCE(SUM(
    COALESCE(CAST("usage".input_price_per_1m AS DOUBLE PRECISION), 0)
      * GREATEST(COALESCE("usage".cache_read_input_tokens, 0), 0)::DOUBLE PRECISION
      / 1000000.0
  ), 0) AS savings_estimated_full_cost_usd
FROM (
  SELECT
    "range_usage".*,
    "range_usage".status NOT IN ('pending', 'streaming')
      AND "range_usage".provider_name NOT IN ('unknown', 'pending')
      AS dashboard_eligible
  FROM usage_billing_facts AS "range_usage"
) AS "usage"
"#,
        );
        let mut has_where = false;

        builder.push(if has_where { " AND " } else { " WHERE " });
        has_where = true;
        builder
            .push("\"usage\".created_at >= TO_TIMESTAMP(")
            .push_bind(created_from_unix_secs as f64)
            .push("::double precision)");
        builder.push(if has_where { " AND " } else { " WHERE " });
        builder
            .push("\"usage\".created_at < TO_TIMESTAMP(")
            .push_bind(created_until_unix_secs as f64)
            .push("::double precision)");
        if let Some(user_id) = user_id {
            builder.push(if has_where { " AND " } else { " WHERE " });
            builder
                .push("\"usage\".user_id = ")
                .push_bind(user_id.to_string());
        }

        let row = builder
            .build()
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?;
        Ok(StoredUsageDashboardStatsSummary {
            usage: decode_dashboard_summary_row(&row)?,
            cost_savings: StoredUsageCostSavingsSummary {
                cache_read_tokens: row
                    .try_get::<i64, _>("savings_cache_read_tokens")
                    .map_postgres_err()?
                    .max(0) as u64,
                cache_read_cost_usd: row
                    .try_get::<f64, _>("savings_cache_read_cost_usd")
                    .map_postgres_err()?,
                cache_creation_cost_usd: row
                    .try_get::<f64, _>("savings_cache_creation_cost_usd")
                    .map_postgres_err()?,
                estimated_full_cost_usd: row
                    .try_get::<f64, _>("savings_estimated_full_cost_usd")
                    .map_postgres_err()?,
            },
        })
    }

    pub(in crate::usage) async fn summarize_dashboard_usage_raw(
        &self,
        created_from_unix_secs: u64,
        created_until_unix_secs: u64,
        user_id: Option<&str>,
    ) -> Result<StoredUsageDashboardSummary, DataLayerError> {
        Ok(self
            .summarize_dashboard_stats_raw(created_from_unix_secs, created_until_unix_secs, user_id)
            .await?
            .usage)
    }

    async fn summarize_dashboard_provider_counts_from_hourly_aggregates(
        &self,
        start_utc: DateTime<Utc>,
        end_utc: DateTime<Utc>,
    ) -> Result<Vec<StoredUsageDashboardProviderCount>, DataLayerError> {
        if start_utc >= end_utc {
            return Ok(Vec::new());
        }

        let mut rows = sqlx::query(
            r#"
SELECT
  provider_name,
  COALESCE(SUM(total_requests), 0)::BIGINT AS request_count
FROM stats_hourly_provider
WHERE hour_utc >= $1
  AND hour_utc < $2
GROUP BY provider_name
ORDER BY request_count DESC, provider_name ASC
"#,
        )
        .bind(start_utc)
        .bind(end_utc)
        .fetch(&self.pool);

        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(StoredUsageDashboardProviderCount {
                provider_name: row
                    .try_get::<String, _>("provider_name")
                    .map_postgres_err()?,
                request_count: row
                    .try_get::<i64, _>("request_count")
                    .map_postgres_err()?
                    .max(0) as u64,
            });
        }
        Ok(items)
    }

    async fn summarize_dashboard_provider_counts_raw(
        &self,
        created_from_unix_secs: u64,
        created_until_unix_secs: u64,
        user_id: Option<&str>,
    ) -> Result<Vec<StoredUsageDashboardProviderCount>, DataLayerError> {
        if created_from_unix_secs >= created_until_unix_secs {
            return Ok(Vec::new());
        }

        let mut builder = QueryBuilder::<Postgres>::new(
            r#"
SELECT
  "usage".provider_name AS provider_name,
  COUNT(*)::BIGINT AS request_count
FROM usage_billing_facts AS "usage"
"#,
        );
        let mut has_where = false;

        builder.push(if has_where { " AND " } else { " WHERE " });
        has_where = true;
        builder
            .push("\"usage\".created_at >= TO_TIMESTAMP(")
            .push_bind(created_from_unix_secs as f64)
            .push("::double precision)");
        builder.push(if has_where { " AND " } else { " WHERE " });
        builder
            .push("\"usage\".created_at < TO_TIMESTAMP(")
            .push_bind(created_until_unix_secs as f64)
            .push("::double precision)");
        builder.push(if has_where { " AND " } else { " WHERE " });
        builder.push("\"usage\".status NOT IN ('pending', 'streaming')");
        builder.push(if has_where { " AND " } else { " WHERE " });
        builder.push("\"usage\".provider_name NOT IN ('unknown', 'pending')");
        if let Some(user_id) = user_id {
            builder.push(if has_where { " AND " } else { " WHERE " });
            builder
                .push("\"usage\".user_id = ")
                .push_bind(user_id.to_string());
        }
        builder.push(
            r#"
GROUP BY "usage".provider_name
ORDER BY request_count DESC, "usage".provider_name ASC
"#,
        );

        let mut rows = builder.build().fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(StoredUsageDashboardProviderCount {
                provider_name: row
                    .try_get::<String, _>("provider_name")
                    .map_postgres_err()?,
                request_count: row
                    .try_get::<i64, _>("request_count")
                    .map_postgres_err()?
                    .max(0) as u64,
            });
        }
        Ok(items)
    }

    pub async fn summarize_dashboard_usage(
        &self,
        query: &UsageDashboardSummaryQuery,
    ) -> Result<StoredUsageDashboardSummary, DataLayerError> {
        let cutoff_utc = match self.read_stats_daily_cutoff_date().await {
            Ok(value) => value,
            Err(err) if dashboard_should_fallback_to_raw_on_aggregate_error(&err) => {
                return self
                    .summarize_dashboard_usage_raw(
                        query.created_from_unix_secs,
                        query.created_until_unix_secs,
                        query.user_id.as_deref(),
                    )
                    .await;
            }
            Err(err) => return Err(err),
        };
        let Some(cutoff_utc) = cutoff_utc else {
            return self
                .summarize_dashboard_usage_raw(
                    query.created_from_unix_secs,
                    query.created_until_unix_secs,
                    query.user_id.as_deref(),
                )
                .await;
        };
        let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
        let end_utc = dashboard_unix_secs_to_utc(query.created_until_unix_secs);
        let split = split_dashboard_daily_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self
                .summarize_dashboard_usage_raw(
                    query.created_from_unix_secs,
                    query.created_until_unix_secs,
                    query.user_id.as_deref(),
                )
                .await;
        };

        let mut summary = StoredUsageDashboardSummary::default();
        if let Some((raw_start, raw_end)) = split.raw_leading {
            let raw = self
                .summarize_dashboard_usage_raw(
                    dashboard_utc_to_unix_secs(raw_start),
                    dashboard_utc_to_unix_secs(raw_end),
                    query.user_id.as_deref(),
                )
                .await?;
            absorb_dashboard_summary(&mut summary, &raw);
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            let aggregate = match self
                .summarize_dashboard_usage_from_daily_aggregates(
                    aggregate_start,
                    aggregate_end,
                    query.user_id.as_deref(),
                )
                .await
            {
                Ok(value) => value,
                Err(err) if dashboard_should_fallback_to_raw_on_aggregate_error(&err) => {
                    return self
                        .summarize_dashboard_usage_raw(
                            query.created_from_unix_secs,
                            query.created_until_unix_secs,
                            query.user_id.as_deref(),
                        )
                        .await;
                }
                Err(err) => return Err(err),
            };
            absorb_dashboard_summary(&mut summary, &aggregate);
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            let raw = self
                .summarize_dashboard_usage_raw(
                    dashboard_utc_to_unix_secs(raw_start),
                    dashboard_utc_to_unix_secs(raw_end),
                    query.user_id.as_deref(),
                )
                .await?;
            absorb_dashboard_summary(&mut summary, &raw);
        }

        Ok(summary)
    }

    pub async fn summarize_dashboard_stats(
        &self,
        query: &UsageDashboardSummaryQuery,
    ) -> Result<StoredUsageDashboardStatsSummary, DataLayerError> {
        if query.created_from_unix_secs >= query.created_until_unix_secs {
            return Ok(StoredUsageDashboardStatsSummary::default());
        }

        let cutoff_utc = match self.read_stats_daily_cutoff_date().await {
            Ok(value) => value,
            Err(err) if dashboard_should_fallback_to_raw_on_aggregate_error(&err) => {
                return self
                    .summarize_dashboard_stats_raw(
                        query.created_from_unix_secs,
                        query.created_until_unix_secs,
                        query.user_id.as_deref(),
                    )
                    .await;
            }
            Err(err) => return Err(err),
        };
        let Some(cutoff_utc) = cutoff_utc else {
            return self
                .summarize_dashboard_stats_raw(
                    query.created_from_unix_secs,
                    query.created_until_unix_secs,
                    query.user_id.as_deref(),
                )
                .await;
        };

        let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
        let end_utc = dashboard_unix_secs_to_utc(query.created_until_unix_secs);
        let split = split_dashboard_daily_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self
                .summarize_dashboard_stats_raw(
                    query.created_from_unix_secs,
                    query.created_until_unix_secs,
                    query.user_id.as_deref(),
                )
                .await;
        };

        let mut summary = StoredUsageDashboardStatsSummary::default();
        if let Some((raw_start, raw_end)) = split.raw_leading {
            absorb_dashboard_stats_summary(
                &mut summary,
                self.summarize_dashboard_stats_raw(
                    dashboard_utc_to_unix_secs(raw_start),
                    dashboard_utc_to_unix_secs(raw_end),
                    query.user_id.as_deref(),
                )
                .await?,
            );
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            let usage = match self
                .summarize_dashboard_usage_from_daily_aggregates(
                    aggregate_start,
                    aggregate_end,
                    query.user_id.as_deref(),
                )
                .await
            {
                Ok(value) => value,
                Err(err) if dashboard_should_fallback_to_raw_on_aggregate_error(&err) => {
                    return self
                        .summarize_dashboard_stats_raw(
                            query.created_from_unix_secs,
                            query.created_until_unix_secs,
                            query.user_id.as_deref(),
                        )
                        .await;
                }
                Err(err) => return Err(err),
            };
            let cost_savings = match self
                .summarize_usage_cost_savings_from_daily_aggregates(
                    aggregate_start,
                    aggregate_end,
                    query.user_id.as_deref(),
                    None,
                    None,
                )
                .await
            {
                Ok(value) => value,
                Err(err) if dashboard_should_fallback_to_raw_on_aggregate_error(&err) => {
                    return self
                        .summarize_dashboard_stats_raw(
                            query.created_from_unix_secs,
                            query.created_until_unix_secs,
                            query.user_id.as_deref(),
                        )
                        .await;
                }
                Err(err) => return Err(err),
            };
            absorb_dashboard_stats_summary(
                &mut summary,
                StoredUsageDashboardStatsSummary {
                    usage,
                    cost_savings,
                },
            );
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            absorb_dashboard_stats_summary(
                &mut summary,
                self.summarize_dashboard_stats_raw(
                    dashboard_utc_to_unix_secs(raw_start),
                    dashboard_utc_to_unix_secs(raw_end),
                    query.user_id.as_deref(),
                )
                .await?,
            );
        }
        Ok(summary)
    }

    async fn list_dashboard_daily_breakdown_from_daily_aggregates(
        &self,
        start_day_utc: DateTime<Utc>,
        end_day_utc: DateTime<Utc>,
        user_id: Option<&str>,
    ) -> Result<Vec<StoredUsageDashboardDailyBreakdownRow>, DataLayerError> {
        if start_day_utc >= end_day_utc {
            return Ok(Vec::new());
        }

        let sql = if user_id.is_some() {
            r#"
SELECT
  TO_CHAR(date, 'YYYY-MM-DD') AS date,
  model,
  provider_name AS provider,
  COALESCE(SUM(total_requests), 0)::BIGINT AS requests,
  COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens,
  COALESCE(SUM(total_cost), 0)::DOUBLE PRECISION AS total_cost_usd,
  COALESCE(SUM(response_time_sum_ms), 0) AS response_time_sum_ms,
  COALESCE(SUM(response_time_samples), 0)::BIGINT AS response_time_samples
FROM stats_user_daily_model_provider
WHERE user_id = $1
  AND date >= $2
  AND date < $3
GROUP BY date, model, provider_name
ORDER BY date ASC, total_cost_usd DESC, model ASC, provider_name ASC
"#
        } else {
            r#"
SELECT
  TO_CHAR(date, 'YYYY-MM-DD') AS date,
  model,
  provider_name AS provider,
  COALESCE(SUM(total_requests), 0)::BIGINT AS requests,
  COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens,
  COALESCE(SUM(total_cost), 0)::DOUBLE PRECISION AS total_cost_usd,
  COALESCE(SUM(response_time_sum_ms), 0) AS response_time_sum_ms,
  COALESCE(SUM(response_time_samples), 0)::BIGINT AS response_time_samples
FROM stats_daily_model_provider
WHERE date >= $1
  AND date < $2
GROUP BY date, model, provider_name
ORDER BY date ASC, total_cost_usd DESC, model ASC, provider_name ASC
"#
        };

        let mut rows = if let Some(user_id) = user_id {
            sqlx::query(sql)
                .bind(user_id)
                .bind(start_day_utc)
                .bind(end_day_utc)
                .fetch(&self.pool)
        } else {
            sqlx::query(sql)
                .bind(start_day_utc)
                .bind(end_day_utc)
                .fetch(&self.pool)
        };

        let mut items = Vec::new();
        let mut detailed_dates = std::collections::BTreeSet::<String>::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            let item = decode_dashboard_daily_breakdown_row(&row)?;
            detailed_dates.insert(item.date.clone());
            items.push(item);
        }
        for item in self
            .list_dashboard_daily_breakdown_from_daily_totals(start_day_utc, end_day_utc, user_id)
            .await?
        {
            if !detailed_dates.contains(&item.date) {
                items.push(item);
            }
        }
        Ok(items)
    }

    pub(in crate::usage) async fn list_dashboard_daily_breakdown_raw(
        &self,
        query: &UsageDashboardDailyBreakdownQuery,
    ) -> Result<Vec<StoredUsageDashboardDailyBreakdownRow>, DataLayerError> {
        let mut builder = QueryBuilder::<Postgres>::new(
            r#"
SELECT
  TO_CHAR(
    date_trunc('day', ("usage".created_at AT TIME ZONE 'UTC') + (
      "#,
        );
        builder.push_bind(query.tz_offset_minutes);
        builder.push(
            r#"::integer * INTERVAL '1 minute'
    )),
    'YYYY-MM-DD'
  ) AS date,
  "usage".model AS model,
  "usage".provider_name AS provider,
  COUNT(*)::BIGINT AS requests,
  COALESCE(SUM("usage".total_tokens), 0)::BIGINT AS total_tokens,
  COALESCE(SUM(COALESCE(CAST("usage".total_cost_usd AS DOUBLE PRECISION), 0)), 0)
    AS total_cost_usd,
  COALESCE(SUM(
    CASE
      WHEN "usage".response_time_ms IS NOT NULL
      THEN GREATEST(COALESCE("usage".response_time_ms, 0), 0)::DOUBLE PRECISION
      ELSE 0
    END
  ), 0) AS response_time_sum_ms,
  COALESCE(SUM(
    CASE
      WHEN "usage".response_time_ms IS NOT NULL THEN 1
      ELSE 0
    END
  ), 0)::BIGINT AS response_time_samples
FROM usage_billing_facts AS "usage"
"#,
        );
        let mut has_where = false;

        builder.push(if has_where { " AND " } else { " WHERE " });
        has_where = true;
        builder
            .push("\"usage\".created_at >= TO_TIMESTAMP(")
            .push_bind(query.created_from_unix_secs as f64)
            .push("::double precision)");
        builder.push(if has_where { " AND " } else { " WHERE " });
        builder
            .push("\"usage\".created_at < TO_TIMESTAMP(")
            .push_bind(query.created_until_unix_secs as f64)
            .push("::double precision)");
        builder.push(if has_where { " AND " } else { " WHERE " });
        builder.push("\"usage\".status NOT IN ('pending', 'streaming')");
        builder.push(if has_where { " AND " } else { " WHERE " });
        builder.push("\"usage\".provider_name NOT IN ('unknown', 'pending')");
        if let Some(user_id) = query.user_id.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            builder
                .push("\"usage\".user_id = ")
                .push_bind(user_id.to_string());
        }
        builder.push(
            r#"
GROUP BY date, "usage".model, "usage".provider_name
ORDER BY date ASC, total_cost_usd DESC, "usage".model ASC, "usage".provider_name ASC
"#,
        );

        let mut rows = builder.build().fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(decode_dashboard_daily_breakdown_row(&row)?);
        }
        Ok(items)
    }

    pub async fn list_dashboard_daily_breakdown(
        &self,
        query: &UsageDashboardDailyBreakdownQuery,
    ) -> Result<Vec<StoredUsageDashboardDailyBreakdownRow>, DataLayerError> {
        if query.tz_offset_minutes != 0 {
            return self.list_dashboard_daily_breakdown_raw(query).await;
        }

        let cutoff_utc = match self.read_stats_daily_cutoff_date().await {
            Ok(value) => value,
            Err(err) if dashboard_should_fallback_to_raw_on_aggregate_error(&err) => {
                return self.list_dashboard_daily_breakdown_raw(query).await;
            }
            Err(err) => return Err(err),
        };
        let Some(cutoff_utc) = cutoff_utc else {
            return self.list_dashboard_daily_breakdown_raw(query).await;
        };
        let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
        let end_utc = dashboard_unix_secs_to_utc(query.created_until_unix_secs);
        let split = split_dashboard_daily_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self.list_dashboard_daily_breakdown_raw(query).await;
        };

        let mut items = Vec::new();
        if let Some((raw_start, raw_end)) = split.raw_leading {
            items.extend(
                self.list_dashboard_daily_breakdown_raw(&UsageDashboardDailyBreakdownQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                    tz_offset_minutes: 0,
                    user_id: query.user_id.clone(),
                })
                .await?,
            );
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            let aggregate_rows = match self
                .list_dashboard_daily_breakdown_from_daily_aggregates(
                    aggregate_start,
                    aggregate_end,
                    query.user_id.as_deref(),
                )
                .await
            {
                Ok(value) => value,
                Err(err) if dashboard_should_fallback_to_raw_on_aggregate_error(&err) => {
                    return self.list_dashboard_daily_breakdown_raw(query).await;
                }
                Err(err) => return Err(err),
            };
            items.extend(aggregate_rows);
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            items.extend(
                self.list_dashboard_daily_breakdown_raw(&UsageDashboardDailyBreakdownQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                    tz_offset_minutes: 0,
                    user_id: query.user_id.clone(),
                })
                .await?,
            );
        }

        Ok(finalize_dashboard_daily_breakdown_rows(items))
    }

    pub async fn summarize_dashboard_provider_counts(
        &self,
        query: &UsageDashboardProviderCountsQuery,
    ) -> Result<Vec<StoredUsageDashboardProviderCount>, DataLayerError> {
        if query.user_id.is_some() {
            return self
                .summarize_dashboard_provider_counts_raw(
                    query.created_from_unix_secs,
                    query.created_until_unix_secs,
                    query.user_id.as_deref(),
                )
                .await;
        }

        let Some(cutoff_utc) = self.read_stats_hourly_cutoff().await? else {
            return self
                .summarize_dashboard_provider_counts_raw(
                    query.created_from_unix_secs,
                    query.created_until_unix_secs,
                    None,
                )
                .await;
        };
        let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
        let end_utc = dashboard_unix_secs_to_utc(query.created_until_unix_secs);
        let split = split_dashboard_hourly_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self
                .summarize_dashboard_provider_counts_raw(
                    query.created_from_unix_secs,
                    query.created_until_unix_secs,
                    None,
                )
                .await;
        };

        let mut grouped = BTreeMap::<String, u64>::new();
        if let Some((raw_start, raw_end)) = split.raw_leading {
            let raw = self
                .summarize_dashboard_provider_counts_raw(
                    dashboard_utc_to_unix_secs(raw_start),
                    dashboard_utc_to_unix_secs(raw_end),
                    None,
                )
                .await?;
            absorb_dashboard_provider_counts(&mut grouped, raw);
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            let aggregate = self
                .summarize_dashboard_provider_counts_from_hourly_aggregates(
                    aggregate_start,
                    aggregate_end,
                )
                .await?;
            absorb_dashboard_provider_counts(&mut grouped, aggregate);
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            let raw = self
                .summarize_dashboard_provider_counts_raw(
                    dashboard_utc_to_unix_secs(raw_start),
                    dashboard_utc_to_unix_secs(raw_end),
                    None,
                )
                .await?;
            absorb_dashboard_provider_counts(&mut grouped, raw);
        }

        Ok(finalize_dashboard_provider_counts(grouped))
    }
}
