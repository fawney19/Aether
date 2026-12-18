use super::windows::{
    dashboard_unix_secs_to_utc, dashboard_utc_to_unix_secs, split_dashboard_daily_aggregate_range,
    split_dashboard_hourly_aggregate_range,
};
use crate::error::SqlxResultExt;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    StoredUsageCacheAffinityHitSummary, StoredUsageCacheAffinityIntervalRow,
    StoredUsageCacheHitSummary, UsageCacheAffinityHitSummaryQuery,
    UsageCacheAffinityIntervalGroupBy, UsageCacheAffinityIntervalQuery, UsageCacheHitSummaryQuery,
};
use aether_data_contracts::DataLayerError;
use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use sqlx::postgres::PgRow;
use sqlx::{Postgres, QueryBuilder, Row};

fn absorb_usage_cache_hit_summary(
    target: &mut StoredUsageCacheHitSummary,
    row: StoredUsageCacheHitSummary,
) {
    target.total_requests = target.total_requests.saturating_add(row.total_requests);
    target.cache_hit_requests = target
        .cache_hit_requests
        .saturating_add(row.cache_hit_requests);
}

fn decode_usage_cache_hit_summary_row(
    row: &PgRow,
) -> Result<StoredUsageCacheHitSummary, DataLayerError> {
    Ok(StoredUsageCacheHitSummary {
        total_requests: row
            .try_get::<i64, _>("total_requests")
            .map_postgres_err()?
            .max(0) as u64,
        cache_hit_requests: row
            .try_get::<i64, _>("cache_hit_requests")
            .map_postgres_err()?
            .max(0) as u64,
    })
}

fn absorb_usage_cache_affinity_hit_summary(
    target: &mut StoredUsageCacheAffinityHitSummary,
    row: StoredUsageCacheAffinityHitSummary,
) {
    target.total_requests = target.total_requests.saturating_add(row.total_requests);
    target.requests_with_cache_hit = target
        .requests_with_cache_hit
        .saturating_add(row.requests_with_cache_hit);
    target.input_tokens = target.input_tokens.saturating_add(row.input_tokens);
    target.cache_read_tokens = target
        .cache_read_tokens
        .saturating_add(row.cache_read_tokens);
    target.cache_creation_tokens = target
        .cache_creation_tokens
        .saturating_add(row.cache_creation_tokens);
    target.total_input_context = target
        .total_input_context
        .saturating_add(row.total_input_context);
    target.cache_read_cost_usd += row.cache_read_cost_usd;
    target.cache_creation_cost_usd += row.cache_creation_cost_usd;
}

fn decode_usage_cache_affinity_hit_summary_row(
    row: &PgRow,
) -> Result<StoredUsageCacheAffinityHitSummary, DataLayerError> {
    Ok(StoredUsageCacheAffinityHitSummary {
        total_requests: row
            .try_get::<i64, _>("total_requests")
            .map_postgres_err()?
            .max(0) as u64,
        requests_with_cache_hit: row
            .try_get::<i64, _>("requests_with_cache_hit")
            .map_postgres_err()?
            .max(0) as u64,
        input_tokens: row
            .try_get::<i64, _>("input_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        cache_read_tokens: row
            .try_get::<i64, _>("cache_read_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        cache_creation_tokens: row
            .try_get::<i64, _>("cache_creation_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        total_input_context: row
            .try_get::<i64, _>("total_input_context")
            .map_postgres_err()?
            .max(0) as u64,
        cache_read_cost_usd: row
            .try_get::<f64, _>("cache_read_cost_usd")
            .map_postgres_err()?,
        cache_creation_cost_usd: row
            .try_get::<f64, _>("cache_creation_cost_usd")
            .map_postgres_err()?,
    })
}

impl SqlxUsageReadRepository {
    async fn summarize_usage_cache_hit_summary_raw(
        &self,
        query: &UsageCacheHitSummaryQuery,
    ) -> Result<StoredUsageCacheHitSummary, DataLayerError> {
        let mut builder = QueryBuilder::<Postgres>::new(
            r#"
SELECT
  COUNT(*)::BIGINT AS total_requests,
  COUNT(*) FILTER (
    WHERE GREATEST(COALESCE("usage".cache_read_input_tokens, 0), 0) > 0
  )::BIGINT AS cache_hit_requests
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
        if let Some(user_id) = query.user_id.as_deref() {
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
        decode_usage_cache_hit_summary_row(&row)
    }

    pub(in crate::usage) async fn summarize_usage_cache_hit_summary_from_daily_aggregates(
        &self,
        start_day_utc: DateTime<Utc>,
        end_day_utc: DateTime<Utc>,
    ) -> Result<StoredUsageCacheHitSummary, DataLayerError> {
        let row = sqlx::query(
            r#"
SELECT
  COALESCE(SUM(cache_hit_total_requests), 0)::BIGINT AS total_requests,
  COALESCE(SUM(cache_hit_requests), 0)::BIGINT AS cache_hit_requests
FROM stats_daily
WHERE date >= $1
  AND date < $2
"#,
        )
        .bind(start_day_utc)
        .bind(end_day_utc)
        .fetch_one(&self.pool)
        .await
        .map_postgres_err()?;
        decode_usage_cache_hit_summary_row(&row)
    }

    pub(in crate::usage) async fn summarize_usage_cache_hit_summary_from_hourly_aggregates(
        &self,
        start_utc: DateTime<Utc>,
        end_utc: DateTime<Utc>,
    ) -> Result<StoredUsageCacheHitSummary, DataLayerError> {
        let row = sqlx::query(
            r#"
SELECT
  COALESCE(SUM(cache_hit_total_requests), 0)::BIGINT AS total_requests,
  COALESCE(SUM(cache_hit_requests), 0)::BIGINT AS cache_hit_requests
FROM stats_hourly
WHERE hour_utc >= $1
  AND hour_utc < $2
"#,
        )
        .bind(start_utc)
        .bind(end_utc)
        .fetch_one(&self.pool)
        .await
        .map_postgres_err()?;
        decode_usage_cache_hit_summary_row(&row)
    }

    async fn summarize_global_usage_cache_hit_summary_segment(
        &self,
        start_utc: DateTime<Utc>,
        end_utc: DateTime<Utc>,
    ) -> Result<StoredUsageCacheHitSummary, DataLayerError> {
        if start_utc >= end_utc {
            return Ok(StoredUsageCacheHitSummary::default());
        }

        let Some(cutoff_utc) = self.read_stats_hourly_cutoff().await? else {
            return self
                .summarize_usage_cache_hit_summary_raw(&UsageCacheHitSummaryQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(start_utc),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(end_utc),
                    user_id: None,
                })
                .await;
        };

        let split = split_dashboard_hourly_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self
                .summarize_usage_cache_hit_summary_raw(&UsageCacheHitSummaryQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(start_utc),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(end_utc),
                    user_id: None,
                })
                .await;
        };

        let mut summary = StoredUsageCacheHitSummary::default();
        if let Some((raw_start, raw_end)) = split.raw_leading {
            absorb_usage_cache_hit_summary(
                &mut summary,
                self.summarize_usage_cache_hit_summary_raw(&UsageCacheHitSummaryQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                    user_id: None,
                })
                .await?,
            );
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            absorb_usage_cache_hit_summary(
                &mut summary,
                self.summarize_usage_cache_hit_summary_from_hourly_aggregates(
                    aggregate_start,
                    aggregate_end,
                )
                .await?,
            );
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            absorb_usage_cache_hit_summary(
                &mut summary,
                self.summarize_usage_cache_hit_summary_raw(&UsageCacheHitSummaryQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                    user_id: None,
                })
                .await?,
            );
        }

        Ok(summary)
    }

    pub async fn summarize_usage_cache_hit_summary(
        &self,
        query: &UsageCacheHitSummaryQuery,
    ) -> Result<StoredUsageCacheHitSummary, DataLayerError> {
        if query.user_id.is_some() {
            return self.summarize_usage_cache_hit_summary_raw(query).await;
        }

        let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
        let end_utc = dashboard_unix_secs_to_utc(query.created_until_unix_secs);
        let Some(cutoff_utc) = self.read_stats_daily_cutoff_date().await? else {
            return self
                .summarize_global_usage_cache_hit_summary_segment(start_utc, end_utc)
                .await;
        };

        let split = split_dashboard_daily_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self
                .summarize_global_usage_cache_hit_summary_segment(start_utc, end_utc)
                .await;
        };

        let mut summary = StoredUsageCacheHitSummary::default();
        if let Some((raw_start, raw_end)) = split.raw_leading {
            absorb_usage_cache_hit_summary(
                &mut summary,
                self.summarize_global_usage_cache_hit_summary_segment(raw_start, raw_end)
                    .await?,
            );
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            absorb_usage_cache_hit_summary(
                &mut summary,
                self.summarize_usage_cache_hit_summary_from_daily_aggregates(
                    aggregate_start,
                    aggregate_end,
                )
                .await?,
            );
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            absorb_usage_cache_hit_summary(
                &mut summary,
                self.summarize_global_usage_cache_hit_summary_segment(raw_start, raw_end)
                    .await?,
            );
        }

        Ok(summary)
    }

    pub(in crate::usage) async fn summarize_usage_cache_affinity_hit_summary_raw(
        &self,
        query: &UsageCacheAffinityHitSummaryQuery,
    ) -> Result<StoredUsageCacheAffinityHitSummary, DataLayerError> {
        let mut builder = QueryBuilder::<Postgres>::new(
            r#"
SELECT
  COUNT(*)::BIGINT AS total_requests,
  COALESCE(SUM(
    CASE
      WHEN GREATEST(COALESCE("usage".cache_read_input_tokens, 0), 0) > 0 THEN 1
      ELSE 0
    END
  ), 0)::BIGINT AS requests_with_cache_hit,
  COALESCE(SUM(GREATEST(COALESCE("usage".input_tokens, 0), 0)), 0)::BIGINT AS input_tokens,
  COALESCE(SUM(GREATEST(COALESCE("usage".cache_read_input_tokens, 0), 0)), 0)::BIGINT
    AS cache_read_tokens,
  COALESCE(SUM(GREATEST(COALESCE("usage".cache_creation_input_tokens, 0), 0)), 0)::BIGINT
    AS cache_creation_tokens,
  COALESCE(SUM(GREATEST(COALESCE("usage".total_input_context, 0), 0)), 0)::BIGINT
    AS total_input_context,
  COALESCE(SUM(COALESCE(CAST("usage".cache_read_cost_usd AS DOUBLE PRECISION), 0)), 0)
    AS cache_read_cost_usd,
  COALESCE(SUM(COALESCE(CAST("usage".cache_creation_cost_usd AS DOUBLE PRECISION), 0)), 0)
    AS cache_creation_cost_usd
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
        has_where = true;
        builder.push("\"usage\".status = 'completed'");
        if let Some(user_id) = query.user_id.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            builder
                .push("\"usage\".user_id = ")
                .push_bind(user_id.to_string());
        }
        if let Some(api_key_id) = query.api_key_id.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            builder
                .push("\"usage\".api_key_id = ")
                .push_bind(api_key_id.to_string());
        }

        let row = builder
            .build()
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?;
        decode_usage_cache_affinity_hit_summary_row(&row)
    }

    pub(in crate::usage) async fn summarize_usage_cache_affinity_hit_summary_from_daily_aggregates(
        &self,
        start_day_utc: DateTime<Utc>,
        end_day_utc: DateTime<Utc>,
    ) -> Result<StoredUsageCacheAffinityHitSummary, DataLayerError> {
        let row = sqlx::query(
            r#"
SELECT
  COALESCE(SUM(completed_total_requests), 0)::BIGINT AS total_requests,
  COALESCE(SUM(completed_cache_hit_requests), 0)::BIGINT AS requests_with_cache_hit,
  COALESCE(SUM(completed_input_tokens), 0)::BIGINT AS input_tokens,
  COALESCE(SUM(completed_cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  COALESCE(SUM(completed_cache_creation_tokens), 0)::BIGINT AS cache_creation_tokens,
  COALESCE(SUM(completed_total_input_context), 0)::BIGINT AS total_input_context,
  CAST(COALESCE(SUM(completed_cache_read_cost), 0) AS DOUBLE PRECISION) AS cache_read_cost_usd,
  CAST(COALESCE(SUM(completed_cache_creation_cost), 0) AS DOUBLE PRECISION)
    AS cache_creation_cost_usd
FROM stats_daily
WHERE date >= $1
  AND date < $2
"#,
        )
        .bind(start_day_utc)
        .bind(end_day_utc)
        .fetch_one(&self.pool)
        .await
        .map_postgres_err()?;
        decode_usage_cache_affinity_hit_summary_row(&row)
    }

    pub(in crate::usage) async fn summarize_usage_cache_affinity_hit_summary_from_hourly_aggregates(
        &self,
        start_utc: DateTime<Utc>,
        end_utc: DateTime<Utc>,
    ) -> Result<StoredUsageCacheAffinityHitSummary, DataLayerError> {
        let row = sqlx::query(
            r#"
SELECT
  COALESCE(SUM(completed_total_requests), 0)::BIGINT AS total_requests,
  COALESCE(SUM(completed_cache_hit_requests), 0)::BIGINT AS requests_with_cache_hit,
  COALESCE(SUM(completed_input_tokens), 0)::BIGINT AS input_tokens,
  COALESCE(SUM(completed_cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  COALESCE(SUM(completed_cache_creation_tokens), 0)::BIGINT AS cache_creation_tokens,
  COALESCE(SUM(completed_total_input_context), 0)::BIGINT AS total_input_context,
  CAST(COALESCE(SUM(completed_cache_read_cost), 0) AS DOUBLE PRECISION) AS cache_read_cost_usd,
  CAST(COALESCE(SUM(completed_cache_creation_cost), 0) AS DOUBLE PRECISION)
    AS cache_creation_cost_usd
FROM stats_hourly
WHERE hour_utc >= $1
  AND hour_utc < $2
"#,
        )
        .bind(start_utc)
        .bind(end_utc)
        .fetch_one(&self.pool)
        .await
        .map_postgres_err()?;
        decode_usage_cache_affinity_hit_summary_row(&row)
    }

    async fn summarize_global_usage_cache_affinity_hit_summary_segment(
        &self,
        start_utc: DateTime<Utc>,
        end_utc: DateTime<Utc>,
    ) -> Result<StoredUsageCacheAffinityHitSummary, DataLayerError> {
        if start_utc >= end_utc {
            return Ok(StoredUsageCacheAffinityHitSummary::default());
        }

        let Some(cutoff_utc) = self.read_stats_hourly_cutoff().await? else {
            return self
                .summarize_usage_cache_affinity_hit_summary_raw(
                    &UsageCacheAffinityHitSummaryQuery {
                        created_from_unix_secs: dashboard_utc_to_unix_secs(start_utc),
                        created_until_unix_secs: dashboard_utc_to_unix_secs(end_utc),
                        user_id: None,
                        api_key_id: None,
                    },
                )
                .await;
        };

        let split = split_dashboard_hourly_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self
                .summarize_usage_cache_affinity_hit_summary_raw(
                    &UsageCacheAffinityHitSummaryQuery {
                        created_from_unix_secs: dashboard_utc_to_unix_secs(start_utc),
                        created_until_unix_secs: dashboard_utc_to_unix_secs(end_utc),
                        user_id: None,
                        api_key_id: None,
                    },
                )
                .await;
        };

        let mut summary = StoredUsageCacheAffinityHitSummary::default();
        if let Some((raw_start, raw_end)) = split.raw_leading {
            absorb_usage_cache_affinity_hit_summary(
                &mut summary,
                self.summarize_usage_cache_affinity_hit_summary_raw(
                    &UsageCacheAffinityHitSummaryQuery {
                        created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                        created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                        user_id: None,
                        api_key_id: None,
                    },
                )
                .await?,
            );
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            absorb_usage_cache_affinity_hit_summary(
                &mut summary,
                self.summarize_usage_cache_affinity_hit_summary_from_hourly_aggregates(
                    aggregate_start,
                    aggregate_end,
                )
                .await?,
            );
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            absorb_usage_cache_affinity_hit_summary(
                &mut summary,
                self.summarize_usage_cache_affinity_hit_summary_raw(
                    &UsageCacheAffinityHitSummaryQuery {
                        created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                        created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                        user_id: None,
                        api_key_id: None,
                    },
                )
                .await?,
            );
        }

        Ok(summary)
    }

    pub async fn summarize_usage_cache_affinity_hit_summary(
        &self,
        query: &UsageCacheAffinityHitSummaryQuery,
    ) -> Result<StoredUsageCacheAffinityHitSummary, DataLayerError> {
        if query.user_id.is_some() || query.api_key_id.is_some() {
            return self
                .summarize_usage_cache_affinity_hit_summary_raw(query)
                .await;
        }

        let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
        let end_utc = dashboard_unix_secs_to_utc(query.created_until_unix_secs);
        let Some(cutoff_utc) = self.read_stats_daily_cutoff_date().await? else {
            return self
                .summarize_global_usage_cache_affinity_hit_summary_segment(start_utc, end_utc)
                .await;
        };

        let split = split_dashboard_daily_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self
                .summarize_global_usage_cache_affinity_hit_summary_segment(start_utc, end_utc)
                .await;
        };

        let mut summary = StoredUsageCacheAffinityHitSummary::default();
        if let Some((raw_start, raw_end)) = split.raw_leading {
            absorb_usage_cache_affinity_hit_summary(
                &mut summary,
                self.summarize_global_usage_cache_affinity_hit_summary_segment(raw_start, raw_end)
                    .await?,
            );
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            absorb_usage_cache_affinity_hit_summary(
                &mut summary,
                self.summarize_usage_cache_affinity_hit_summary_from_daily_aggregates(
                    aggregate_start,
                    aggregate_end,
                )
                .await?,
            );
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            absorb_usage_cache_affinity_hit_summary(
                &mut summary,
                self.summarize_global_usage_cache_affinity_hit_summary_segment(raw_start, raw_end)
                    .await?,
            );
        }

        Ok(summary)
    }

    pub async fn list_usage_cache_affinity_intervals(
        &self,
        query: &UsageCacheAffinityIntervalQuery,
    ) -> Result<Vec<StoredUsageCacheAffinityIntervalRow>, DataLayerError> {
        let group_column = match query.group_by {
            UsageCacheAffinityIntervalGroupBy::User => "\"usage\".user_id",
            UsageCacheAffinityIntervalGroupBy::ApiKey => "\"usage\".api_key_id",
        };
        let mut builder = QueryBuilder::<Postgres>::new(
            r#"
WITH filtered_usage AS (
  SELECT
    "#,
        );
        builder.push(group_column);
        builder.push(
            r#" AS group_id,
    "usage".username AS username,
    COALESCE("usage".model, '') AS model,
    "usage".created_at AS created_at,
    "usage".id AS usage_id
  FROM "usage"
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
        has_where = true;
        builder.push("\"usage\".status = 'completed'");
        builder.push(if has_where { " AND " } else { " WHERE " });
        builder.push(group_column).push(" IS NOT NULL");
        if let Some(user_id) = query.user_id.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            builder
                .push("\"usage\".user_id = ")
                .push_bind(user_id.to_string());
        }
        if let Some(api_key_id) = query.api_key_id.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            builder
                .push("\"usage\".api_key_id = ")
                .push_bind(api_key_id.to_string());
        }
        builder.push(
            r#"
),
intervals AS (
  SELECT
    group_id,
    username,
    model,
    CAST(EXTRACT(EPOCH FROM created_at) AS BIGINT) AS created_at_unix_secs,
    usage_id,
    CAST((
      EXTRACT(EPOCH FROM (
        created_at - LAG(created_at) OVER (
          PARTITION BY group_id
          ORDER BY created_at ASC, usage_id ASC
        )
      )) / 60.0
    ) AS DOUBLE PRECISION) AS interval_minutes
  FROM filtered_usage
)
SELECT
  group_id,
  username,
  model,
  created_at_unix_secs,
  interval_minutes
FROM intervals
WHERE interval_minutes IS NOT NULL
ORDER BY created_at_unix_secs ASC, group_id ASC, usage_id ASC
"#,
        );

        let mut rows = builder.build().fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(StoredUsageCacheAffinityIntervalRow {
                group_id: row.try_get::<String, _>("group_id").map_postgres_err()?,
                username: row
                    .try_get::<Option<String>, _>("username")
                    .map_postgres_err()?,
                model: row.try_get::<String, _>("model").map_postgres_err()?,
                created_at_unix_secs: row
                    .try_get::<i64, _>("created_at_unix_secs")
                    .map_postgres_err()?
                    .max(0) as u64,
                interval_minutes: row
                    .try_get::<f64, _>("interval_minutes")
                    .map_postgres_err()?,
            });
        }
        Ok(items)
    }
}
