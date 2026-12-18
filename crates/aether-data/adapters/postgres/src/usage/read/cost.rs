use super::windows::{
    dashboard_unix_secs_to_utc, dashboard_utc_to_unix_secs, split_dashboard_daily_aggregate_range,
    split_dashboard_hourly_aggregate_range,
};
use crate::error::SqlxResultExt;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    StoredUsageCostSavingsSummary, StoredUsageSettledCostSummary, UsageCostSavingsSummaryQuery,
    UsageSettledCostSummaryQuery,
};
use aether_data_contracts::DataLayerError;
use chrono::{DateTime, Utc};
use sqlx::postgres::PgRow;
use sqlx::{Postgres, QueryBuilder, Row};

fn absorb_usage_settled_cost_summary(
    target: &mut StoredUsageSettledCostSummary,
    row: StoredUsageSettledCostSummary,
) {
    target.total_cost_usd += row.total_cost_usd;
    target.total_requests = target.total_requests.saturating_add(row.total_requests);
    target.input_tokens = target.input_tokens.saturating_add(row.input_tokens);
    target.output_tokens = target.output_tokens.saturating_add(row.output_tokens);
    target.cache_creation_tokens = target
        .cache_creation_tokens
        .saturating_add(row.cache_creation_tokens);
    target.cache_read_tokens = target
        .cache_read_tokens
        .saturating_add(row.cache_read_tokens);
    target.first_finalized_at_unix_secs = match (
        target.first_finalized_at_unix_secs,
        row.first_finalized_at_unix_secs,
    ) {
        (Some(existing), Some(candidate)) => Some(existing.min(candidate)),
        (None, candidate) => candidate,
        (existing, None) => existing,
    };
    target.last_finalized_at_unix_secs = match (
        target.last_finalized_at_unix_secs,
        row.last_finalized_at_unix_secs,
    ) {
        (Some(existing), Some(candidate)) => Some(existing.max(candidate)),
        (None, candidate) => candidate,
        (existing, None) => existing,
    };
}

fn decode_usage_settled_cost_row(
    row: &PgRow,
) -> Result<StoredUsageSettledCostSummary, DataLayerError> {
    Ok(StoredUsageSettledCostSummary {
        total_cost_usd: row.try_get::<f64, _>("total_cost_usd").map_postgres_err()?,
        total_requests: row
            .try_get::<i64, _>("total_requests")
            .map_postgres_err()?
            .max(0) as u64,
        input_tokens: row
            .try_get::<i64, _>("input_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        output_tokens: row
            .try_get::<i64, _>("output_tokens")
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
        first_finalized_at_unix_secs: row
            .try_get::<Option<i64>, _>("first_finalized_at_unix_secs")
            .map_postgres_err()?
            .map(|value| value.max(0) as u64),
        last_finalized_at_unix_secs: row
            .try_get::<Option<i64>, _>("last_finalized_at_unix_secs")
            .map_postgres_err()?
            .map(|value| value.max(0) as u64),
    })
}

pub(in crate::usage) fn absorb_usage_cost_savings_summary(
    target: &mut StoredUsageCostSavingsSummary,
    row: StoredUsageCostSavingsSummary,
) {
    target.cache_read_tokens = target
        .cache_read_tokens
        .saturating_add(row.cache_read_tokens);
    target.cache_read_cost_usd += row.cache_read_cost_usd;
    target.cache_creation_cost_usd += row.cache_creation_cost_usd;
    target.estimated_full_cost_usd += row.estimated_full_cost_usd;
}

fn decode_usage_cost_savings_row(
    row: &PgRow,
) -> Result<StoredUsageCostSavingsSummary, DataLayerError> {
    Ok(StoredUsageCostSavingsSummary {
        cache_read_tokens: row
            .try_get::<i64, _>("cache_read_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        cache_read_cost_usd: row
            .try_get::<f64, _>("cache_read_cost_usd")
            .map_postgres_err()?,
        cache_creation_cost_usd: row
            .try_get::<f64, _>("cache_creation_cost_usd")
            .map_postgres_err()?,
        estimated_full_cost_usd: row
            .try_get::<f64, _>("estimated_full_cost_usd")
            .map_postgres_err()?,
    })
}

impl SqlxUsageReadRepository {
    async fn summarize_usage_settled_cost_raw(
        &self,
        query: &UsageSettledCostSummaryQuery,
    ) -> Result<StoredUsageSettledCostSummary, DataLayerError> {
        let mut builder = QueryBuilder::<Postgres>::new(
            r#"
SELECT
  COALESCE(SUM(COALESCE(CAST("usage".total_cost_usd AS DOUBLE PRECISION), 0)), 0)
    AS total_cost_usd,
  COUNT(*)::BIGINT AS total_requests,
  COALESCE(SUM(GREATEST(COALESCE("usage".input_tokens, 0), 0)), 0)::BIGINT AS input_tokens,
  COALESCE(SUM(GREATEST(COALESCE("usage".output_tokens, 0), 0)), 0)::BIGINT AS output_tokens,
  COALESCE(SUM(GREATEST(COALESCE("usage".cache_creation_input_tokens, 0), 0)), 0)::BIGINT
    AS cache_creation_tokens,
  COALESCE(SUM(GREATEST(COALESCE("usage".cache_read_input_tokens, 0), 0)), 0)::BIGINT
    AS cache_read_tokens,
  MIN(CAST(EXTRACT(EPOCH FROM "usage".finalized_at) AS BIGINT))
    AS first_finalized_at_unix_secs,
  MAX(CAST(EXTRACT(EPOCH FROM "usage".finalized_at) AS BIGINT))
    AS last_finalized_at_unix_secs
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
            has_where = true;
            builder
                .push("\"usage\".user_id = ")
                .push_bind(user_id.to_string());
        }
        if let Some(api_key_id) = query.api_key_id.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".api_key_id = ")
                .push_bind(api_key_id.to_string());
        }
        builder.push(if has_where { " AND " } else { " WHERE " });
        has_where = true;
        builder.push("\"usage\".billing_status = 'settled'");
        builder.push(if has_where { " AND " } else { " WHERE " });
        builder.push("COALESCE(CAST(\"usage\".total_cost_usd AS DOUBLE PRECISION), 0) > 0");

        let row = builder
            .build()
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?;
        decode_usage_settled_cost_row(&row)
    }

    pub(in crate::usage) async fn summarize_usage_settled_cost_from_daily_aggregates(
        &self,
        start_day_utc: DateTime<Utc>,
        end_day_utc: DateTime<Utc>,
        user_id: Option<&str>,
    ) -> Result<StoredUsageSettledCostSummary, DataLayerError> {
        let row = if let Some(user_id) = user_id {
            sqlx::query(
                r#"
SELECT
  CAST(COALESCE(SUM(settled_total_cost), 0) AS DOUBLE PRECISION) AS total_cost_usd,
  COALESCE(SUM(settled_total_requests), 0)::BIGINT AS total_requests,
  COALESCE(SUM(settled_input_tokens), 0)::BIGINT AS input_tokens,
  COALESCE(SUM(settled_output_tokens), 0)::BIGINT AS output_tokens,
  COALESCE(SUM(settled_cache_creation_tokens), 0)::BIGINT AS cache_creation_tokens,
  COALESCE(SUM(settled_cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  MIN(settled_first_finalized_at_unix_secs) AS first_finalized_at_unix_secs,
  MAX(settled_last_finalized_at_unix_secs) AS last_finalized_at_unix_secs
FROM stats_user_daily
WHERE date >= $1
  AND date < $2
  AND user_id = $3
"#,
            )
            .bind(start_day_utc)
            .bind(end_day_utc)
            .bind(user_id)
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?
        } else {
            sqlx::query(
                r#"
SELECT
  CAST(COALESCE(SUM(settled_total_cost), 0) AS DOUBLE PRECISION) AS total_cost_usd,
  COALESCE(SUM(settled_total_requests), 0)::BIGINT AS total_requests,
  COALESCE(SUM(settled_input_tokens), 0)::BIGINT AS input_tokens,
  COALESCE(SUM(settled_output_tokens), 0)::BIGINT AS output_tokens,
  COALESCE(SUM(settled_cache_creation_tokens), 0)::BIGINT AS cache_creation_tokens,
  COALESCE(SUM(settled_cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  MIN(settled_first_finalized_at_unix_secs) AS first_finalized_at_unix_secs,
  MAX(settled_last_finalized_at_unix_secs) AS last_finalized_at_unix_secs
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
        decode_usage_settled_cost_row(&row)
    }

    pub(in crate::usage) async fn summarize_usage_settled_cost_from_hourly_aggregates(
        &self,
        start_utc: DateTime<Utc>,
        end_utc: DateTime<Utc>,
        user_id: Option<&str>,
    ) -> Result<StoredUsageSettledCostSummary, DataLayerError> {
        let row = if let Some(user_id) = user_id {
            sqlx::query(
                r#"
SELECT
  CAST(COALESCE(SUM(settled_total_cost), 0) AS DOUBLE PRECISION) AS total_cost_usd,
  COALESCE(SUM(settled_total_requests), 0)::BIGINT AS total_requests,
  COALESCE(SUM(settled_input_tokens), 0)::BIGINT AS input_tokens,
  COALESCE(SUM(settled_output_tokens), 0)::BIGINT AS output_tokens,
  COALESCE(SUM(settled_cache_creation_tokens), 0)::BIGINT AS cache_creation_tokens,
  COALESCE(SUM(settled_cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  MIN(settled_first_finalized_at_unix_secs) AS first_finalized_at_unix_secs,
  MAX(settled_last_finalized_at_unix_secs) AS last_finalized_at_unix_secs
FROM stats_hourly_user
WHERE hour_utc >= $1
  AND hour_utc < $2
  AND user_id = $3
"#,
            )
            .bind(start_utc)
            .bind(end_utc)
            .bind(user_id)
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?
        } else {
            sqlx::query(
                r#"
SELECT
  CAST(COALESCE(SUM(settled_total_cost), 0) AS DOUBLE PRECISION) AS total_cost_usd,
  COALESCE(SUM(settled_total_requests), 0)::BIGINT AS total_requests,
  COALESCE(SUM(settled_input_tokens), 0)::BIGINT AS input_tokens,
  COALESCE(SUM(settled_output_tokens), 0)::BIGINT AS output_tokens,
  COALESCE(SUM(settled_cache_creation_tokens), 0)::BIGINT AS cache_creation_tokens,
  COALESCE(SUM(settled_cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  MIN(settled_first_finalized_at_unix_secs) AS first_finalized_at_unix_secs,
  MAX(settled_last_finalized_at_unix_secs) AS last_finalized_at_unix_secs
FROM stats_hourly
WHERE hour_utc >= $1
  AND hour_utc < $2
"#,
            )
            .bind(start_utc)
            .bind(end_utc)
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?
        };
        decode_usage_settled_cost_row(&row)
    }

    async fn summarize_usage_settled_cost_segment(
        &self,
        start_utc: DateTime<Utc>,
        end_utc: DateTime<Utc>,
        user_id: Option<&str>,
    ) -> Result<StoredUsageSettledCostSummary, DataLayerError> {
        if start_utc >= end_utc {
            return Ok(StoredUsageSettledCostSummary::default());
        }

        let Some(cutoff_utc) = self.read_stats_hourly_cutoff().await? else {
            return self
                .summarize_usage_settled_cost_raw(&UsageSettledCostSummaryQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(start_utc),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(end_utc),
                    user_id: user_id.map(ToOwned::to_owned),
                    api_key_id: None,
                })
                .await;
        };

        let split = split_dashboard_hourly_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self
                .summarize_usage_settled_cost_raw(&UsageSettledCostSummaryQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(start_utc),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(end_utc),
                    user_id: user_id.map(ToOwned::to_owned),
                    api_key_id: None,
                })
                .await;
        };

        let mut summary = StoredUsageSettledCostSummary::default();
        if let Some((raw_start, raw_end)) = split.raw_leading {
            absorb_usage_settled_cost_summary(
                &mut summary,
                self.summarize_usage_settled_cost_raw(&UsageSettledCostSummaryQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                    user_id: user_id.map(ToOwned::to_owned),
                    api_key_id: None,
                })
                .await?,
            );
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            absorb_usage_settled_cost_summary(
                &mut summary,
                self.summarize_usage_settled_cost_from_hourly_aggregates(
                    aggregate_start,
                    aggregate_end,
                    user_id,
                )
                .await?,
            );
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            absorb_usage_settled_cost_summary(
                &mut summary,
                self.summarize_usage_settled_cost_raw(&UsageSettledCostSummaryQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                    user_id: user_id.map(ToOwned::to_owned),
                    api_key_id: None,
                })
                .await?,
            );
        }

        Ok(summary)
    }

    pub async fn summarize_usage_settled_cost(
        &self,
        query: &UsageSettledCostSummaryQuery,
    ) -> Result<StoredUsageSettledCostSummary, DataLayerError> {
        let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
        let end_utc = dashboard_unix_secs_to_utc(query.created_until_unix_secs);
        if query.api_key_id.is_some() {
            return self.summarize_usage_settled_cost_raw(query).await;
        }
        let user_id = query.user_id.as_deref();
        let Some(cutoff_utc) = self.read_stats_daily_cutoff_date().await? else {
            return self
                .summarize_usage_settled_cost_segment(start_utc, end_utc, user_id)
                .await;
        };

        let split = split_dashboard_daily_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self
                .summarize_usage_settled_cost_segment(start_utc, end_utc, user_id)
                .await;
        };

        let mut summary = StoredUsageSettledCostSummary::default();
        if let Some((raw_start, raw_end)) = split.raw_leading {
            absorb_usage_settled_cost_summary(
                &mut summary,
                self.summarize_usage_settled_cost_segment(raw_start, raw_end, user_id)
                    .await?,
            );
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            absorb_usage_settled_cost_summary(
                &mut summary,
                self.summarize_usage_settled_cost_from_daily_aggregates(
                    aggregate_start,
                    aggregate_end,
                    user_id,
                )
                .await?,
            );
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            absorb_usage_settled_cost_summary(
                &mut summary,
                self.summarize_usage_settled_cost_segment(raw_start, raw_end, user_id)
                    .await?,
            );
        }

        Ok(summary)
    }

    pub(in crate::usage) async fn summarize_usage_cost_savings_raw_from_range(
        &self,
        start_utc: DateTime<Utc>,
        end_utc: DateTime<Utc>,
        user_id: Option<&str>,
        provider_name: Option<&str>,
        model: Option<&str>,
    ) -> Result<StoredUsageCostSavingsSummary, DataLayerError> {
        if start_utc >= end_utc {
            return Ok(StoredUsageCostSavingsSummary::default());
        }

        let mut builder = QueryBuilder::<Postgres>::new(
            r#"
SELECT
  COALESCE(SUM(GREATEST(COALESCE("usage".cache_read_input_tokens, 0), 0)), 0)::BIGINT
    AS cache_read_tokens,
  COALESCE(SUM(COALESCE(CAST("usage".cache_read_cost_usd AS DOUBLE PRECISION), 0)), 0)
    AS cache_read_cost_usd,
  COALESCE(SUM(COALESCE(CAST("usage".cache_creation_cost_usd AS DOUBLE PRECISION), 0)), 0)
    AS cache_creation_cost_usd,
  COALESCE(SUM(
    COALESCE(
      CAST("usage".input_price_per_1m AS DOUBLE PRECISION),
      0
    ) * GREATEST(COALESCE("usage".cache_read_input_tokens, 0), 0)::DOUBLE PRECISION / 1000000.0
  ), 0) AS estimated_full_cost_usd
FROM usage_billing_facts AS "usage"
"#,
        );
        builder
            .push(" WHERE \"usage\".created_at >= ")
            .push_bind(start_utc);
        builder
            .push(" AND \"usage\".created_at < ")
            .push_bind(end_utc);
        if let Some(user_id) = user_id {
            builder.push(" AND ");
            builder
                .push("\"usage\".user_id = ")
                .push_bind(user_id.to_string());
        }
        if let Some(provider_name) = provider_name {
            builder.push(" AND ");
            builder
                .push("\"usage\".provider_name = ")
                .push_bind(provider_name.to_string());
        }
        if let Some(model) = model {
            builder.push(" AND ");
            builder
                .push("\"usage\".model = ")
                .push_bind(model.to_string());
        }

        let row = builder
            .build()
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?;
        decode_usage_cost_savings_row(&row)
    }

    pub(in crate::usage) async fn summarize_usage_cost_savings_from_daily_aggregates(
        &self,
        start_day_utc: DateTime<Utc>,
        end_day_utc: DateTime<Utc>,
        user_id: Option<&str>,
        provider_name: Option<&str>,
        model: Option<&str>,
    ) -> Result<StoredUsageCostSavingsSummary, DataLayerError> {
        if start_day_utc >= end_day_utc {
            return Ok(StoredUsageCostSavingsSummary::default());
        }

        let row = match (user_id, provider_name, model) {
            (None, None, None) => sqlx::query(
                r#"
SELECT
  COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  COALESCE(SUM(cache_read_cost), 0)::DOUBLE PRECISION AS cache_read_cost_usd,
  COALESCE(SUM(cache_creation_cost), 0)::DOUBLE PRECISION AS cache_creation_cost_usd,
  COALESCE(SUM(estimated_full_cost), 0)::DOUBLE PRECISION AS estimated_full_cost_usd
FROM stats_daily_cost_savings
WHERE date >= $1
  AND date < $2
"#,
            )
            .bind(start_day_utc)
            .bind(end_day_utc)
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?,
            (None, Some(provider_name), None) => sqlx::query(
                r#"
SELECT
  COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  COALESCE(SUM(cache_read_cost), 0)::DOUBLE PRECISION AS cache_read_cost_usd,
  COALESCE(SUM(cache_creation_cost), 0)::DOUBLE PRECISION AS cache_creation_cost_usd,
  COALESCE(SUM(estimated_full_cost), 0)::DOUBLE PRECISION AS estimated_full_cost_usd
FROM stats_daily_cost_savings_provider
WHERE provider_name = $1
  AND date >= $2
  AND date < $3
"#,
            )
            .bind(provider_name)
            .bind(start_day_utc)
            .bind(end_day_utc)
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?,
            (None, None, Some(model)) => sqlx::query(
                r#"
SELECT
  COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  COALESCE(SUM(cache_read_cost), 0)::DOUBLE PRECISION AS cache_read_cost_usd,
  COALESCE(SUM(cache_creation_cost), 0)::DOUBLE PRECISION AS cache_creation_cost_usd,
  COALESCE(SUM(estimated_full_cost), 0)::DOUBLE PRECISION AS estimated_full_cost_usd
FROM stats_daily_cost_savings_model
WHERE model = $1
  AND date >= $2
  AND date < $3
"#,
            )
            .bind(model)
            .bind(start_day_utc)
            .bind(end_day_utc)
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?,
            (None, Some(provider_name), Some(model)) => sqlx::query(
                r#"
SELECT
  COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  COALESCE(SUM(cache_read_cost), 0)::DOUBLE PRECISION AS cache_read_cost_usd,
  COALESCE(SUM(cache_creation_cost), 0)::DOUBLE PRECISION AS cache_creation_cost_usd,
  COALESCE(SUM(estimated_full_cost), 0)::DOUBLE PRECISION AS estimated_full_cost_usd
FROM stats_daily_cost_savings_model_provider
WHERE provider_name = $1
  AND model = $2
  AND date >= $3
  AND date < $4
"#,
            )
            .bind(provider_name)
            .bind(model)
            .bind(start_day_utc)
            .bind(end_day_utc)
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?,
            (Some(user_id), None, None) => sqlx::query(
                r#"
SELECT
  COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  COALESCE(SUM(cache_read_cost), 0)::DOUBLE PRECISION AS cache_read_cost_usd,
  COALESCE(SUM(cache_creation_cost), 0)::DOUBLE PRECISION AS cache_creation_cost_usd,
  COALESCE(SUM(estimated_full_cost), 0)::DOUBLE PRECISION AS estimated_full_cost_usd
FROM stats_user_daily_cost_savings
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
            .map_postgres_err()?,
            (Some(user_id), Some(provider_name), None) => sqlx::query(
                r#"
SELECT
  COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  COALESCE(SUM(cache_read_cost), 0)::DOUBLE PRECISION AS cache_read_cost_usd,
  COALESCE(SUM(cache_creation_cost), 0)::DOUBLE PRECISION AS cache_creation_cost_usd,
  COALESCE(SUM(estimated_full_cost), 0)::DOUBLE PRECISION AS estimated_full_cost_usd
FROM stats_user_daily_cost_savings_provider
WHERE user_id = $1
  AND provider_name = $2
  AND date >= $3
  AND date < $4
"#,
            )
            .bind(user_id)
            .bind(provider_name)
            .bind(start_day_utc)
            .bind(end_day_utc)
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?,
            (Some(user_id), None, Some(model)) => sqlx::query(
                r#"
SELECT
  COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  COALESCE(SUM(cache_read_cost), 0)::DOUBLE PRECISION AS cache_read_cost_usd,
  COALESCE(SUM(cache_creation_cost), 0)::DOUBLE PRECISION AS cache_creation_cost_usd,
  COALESCE(SUM(estimated_full_cost), 0)::DOUBLE PRECISION AS estimated_full_cost_usd
FROM stats_user_daily_cost_savings_model
WHERE user_id = $1
  AND model = $2
  AND date >= $3
  AND date < $4
"#,
            )
            .bind(user_id)
            .bind(model)
            .bind(start_day_utc)
            .bind(end_day_utc)
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?,
            (Some(user_id), Some(provider_name), Some(model)) => sqlx::query(
                r#"
SELECT
  COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  COALESCE(SUM(cache_read_cost), 0)::DOUBLE PRECISION AS cache_read_cost_usd,
  COALESCE(SUM(cache_creation_cost), 0)::DOUBLE PRECISION AS cache_creation_cost_usd,
  COALESCE(SUM(estimated_full_cost), 0)::DOUBLE PRECISION AS estimated_full_cost_usd
FROM stats_user_daily_cost_savings_model_provider
WHERE user_id = $1
  AND provider_name = $2
  AND model = $3
  AND date >= $4
  AND date < $5
"#,
            )
            .bind(user_id)
            .bind(provider_name)
            .bind(model)
            .bind(start_day_utc)
            .bind(end_day_utc)
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?,
        };

        decode_usage_cost_savings_row(&row)
    }

    pub async fn summarize_usage_cost_savings(
        &self,
        query: &UsageCostSavingsSummaryQuery,
    ) -> Result<StoredUsageCostSavingsSummary, DataLayerError> {
        let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
        let end_utc = dashboard_unix_secs_to_utc(query.created_until_unix_secs);
        let user_id = query.user_id.as_deref();
        let provider_name = query.provider_name.as_deref();
        let model = query.model.as_deref();

        if start_utc >= end_utc {
            return Ok(StoredUsageCostSavingsSummary::default());
        }

        let Some(cutoff_utc) = self.read_stats_daily_cutoff_date().await? else {
            return self
                .summarize_usage_cost_savings_raw_from_range(
                    start_utc,
                    end_utc,
                    user_id,
                    provider_name,
                    model,
                )
                .await;
        };

        let split = split_dashboard_daily_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self
                .summarize_usage_cost_savings_raw_from_range(
                    start_utc,
                    end_utc,
                    user_id,
                    provider_name,
                    model,
                )
                .await;
        };

        let mut summary = StoredUsageCostSavingsSummary::default();
        if let Some((raw_start, raw_end)) = split.raw_leading {
            absorb_usage_cost_savings_summary(
                &mut summary,
                self.summarize_usage_cost_savings_raw_from_range(
                    raw_start,
                    raw_end,
                    user_id,
                    provider_name,
                    model,
                )
                .await?,
            );
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            absorb_usage_cost_savings_summary(
                &mut summary,
                self.summarize_usage_cost_savings_from_daily_aggregates(
                    aggregate_start,
                    aggregate_end,
                    user_id,
                    provider_name,
                    model,
                )
                .await?,
            );
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            absorb_usage_cost_savings_summary(
                &mut summary,
                self.summarize_usage_cost_savings_raw_from_range(
                    raw_start,
                    raw_end,
                    user_id,
                    provider_name,
                    model,
                )
                .await?,
            );
        }
        Ok(summary)
    }
}
