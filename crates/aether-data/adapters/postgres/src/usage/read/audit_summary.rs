use super::filters::push_usage_user_scope;
use super::windows::{
    dashboard_unix_secs_to_utc, dashboard_utc_to_unix_secs, split_dashboard_daily_aggregate_range,
};
use crate::error::SqlxResultExt;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{StoredUsageAuditSummary, UsageAuditSummaryQuery};
use aether_data_contracts::DataLayerError;
use chrono::{DateTime, Utc};
use sqlx::postgres::PgRow;
use sqlx::{Postgres, QueryBuilder, Row};

fn absorb_usage_audit_summary(target: &mut StoredUsageAuditSummary, row: StoredUsageAuditSummary) {
    target.total_requests = target.total_requests.saturating_add(row.total_requests);
    target.input_tokens = target.input_tokens.saturating_add(row.input_tokens);
    target.output_tokens = target.output_tokens.saturating_add(row.output_tokens);
    target.recorded_total_tokens = target
        .recorded_total_tokens
        .saturating_add(row.recorded_total_tokens);
    target.cache_creation_tokens = target
        .cache_creation_tokens
        .saturating_add(row.cache_creation_tokens);
    target.cache_creation_ephemeral_5m_tokens = target
        .cache_creation_ephemeral_5m_tokens
        .saturating_add(row.cache_creation_ephemeral_5m_tokens);
    target.cache_creation_ephemeral_1h_tokens = target
        .cache_creation_ephemeral_1h_tokens
        .saturating_add(row.cache_creation_ephemeral_1h_tokens);
    target.cache_read_tokens = target
        .cache_read_tokens
        .saturating_add(row.cache_read_tokens);
    target.total_cost_usd += row.total_cost_usd;
    target.actual_total_cost_usd += row.actual_total_cost_usd;
    target.cache_creation_cost_usd += row.cache_creation_cost_usd;
    target.cache_read_cost_usd += row.cache_read_cost_usd;
    target.total_response_time_ms += row.total_response_time_ms;
    target.error_requests = target.error_requests.saturating_add(row.error_requests);
}

fn decode_usage_audit_summary_row(row: &PgRow) -> Result<StoredUsageAuditSummary, DataLayerError> {
    Ok(StoredUsageAuditSummary {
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
        recorded_total_tokens: row
            .try_get::<i64, _>("recorded_total_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        cache_creation_tokens: row
            .try_get::<i64, _>("cache_creation_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        cache_creation_ephemeral_5m_tokens: row
            .try_get::<i64, _>("cache_creation_ephemeral_5m_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        cache_creation_ephemeral_1h_tokens: row
            .try_get::<i64, _>("cache_creation_ephemeral_1h_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        cache_read_tokens: row
            .try_get::<i64, _>("cache_read_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        total_cost_usd: row.try_get::<f64, _>("total_cost_usd").map_postgres_err()?,
        actual_total_cost_usd: row
            .try_get::<f64, _>("actual_total_cost_usd")
            .map_postgres_err()?,
        cache_creation_cost_usd: row
            .try_get::<f64, _>("cache_creation_cost_usd")
            .map_postgres_err()?,
        cache_read_cost_usd: row
            .try_get::<f64, _>("cache_read_cost_usd")
            .map_postgres_err()?,
        total_response_time_ms: row
            .try_get::<f64, _>("total_response_time_ms")
            .map_postgres_err()?,
        error_requests: row
            .try_get::<i64, _>("error_requests")
            .map_postgres_err()?
            .max(0) as u64,
    })
}

pub(in crate::usage) fn daily_audit_summary_query(
    start_day_utc: DateTime<Utc>,
    end_day_utc: DateTime<Utc>,
    user_id: Option<&str>,
    user_ids: Option<&[String]>,
) -> QueryBuilder<'static, Postgres> {
    let scoped_to_users = user_id.is_some() || user_ids.is_some();
    let mut builder = QueryBuilder::<Postgres>::new(
        r#"
SELECT
  COALESCE(SUM(total_requests), 0)::BIGINT AS total_requests,
  COALESCE(SUM(input_tokens), 0)::BIGINT AS input_tokens,
  COALESCE(SUM(output_tokens), 0)::BIGINT AS output_tokens,
  COALESCE(SUM(
    CASE
      WHEN effective_input_tokens = 0 AND total_input_context = 0 AND input_tokens > 0
      THEN input_tokens
      ELSE effective_input_tokens
    END
    + output_tokens + cache_creation_tokens + cache_read_tokens
  ), 0)::BIGINT AS recorded_total_tokens,
  COALESCE(SUM(cache_creation_tokens), 0)::BIGINT AS cache_creation_tokens,
  COALESCE(SUM(cache_creation_ephemeral_5m_tokens), 0)::BIGINT
    AS cache_creation_ephemeral_5m_tokens,
  COALESCE(SUM(cache_creation_ephemeral_1h_tokens), 0)::BIGINT
    AS cache_creation_ephemeral_1h_tokens,
  COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  COALESCE(SUM(total_cost), 0)::DOUBLE PRECISION AS total_cost_usd,
  COALESCE(SUM(actual_total_cost), 0)::DOUBLE PRECISION AS actual_total_cost_usd,
  COALESCE(SUM(cache_creation_cost), 0)::DOUBLE PRECISION AS cache_creation_cost_usd,
  COALESCE(SUM(cache_read_cost), 0)::DOUBLE PRECISION AS cache_read_cost_usd,
  COALESCE(SUM(response_time_sum_ms), 0)::DOUBLE PRECISION AS total_response_time_ms,
  COALESCE(SUM(error_requests), 0)::BIGINT AS error_requests
FROM "#,
    );
    builder.push(if scoped_to_users {
        "stats_user_daily"
    } else {
        "stats_daily"
    });
    builder
        .push(" WHERE date >= ")
        .push_bind(start_day_utc)
        .push(" AND date < ")
        .push_bind(end_day_utc);
    if scoped_to_users {
        push_usage_user_scope(&mut builder, "user_id", user_id, user_ids);
    }

    builder
}

impl SqlxUsageReadRepository {
    pub(in crate::usage) async fn summarize_usage_audits_from_daily_aggregates(
        &self,
        start_day_utc: DateTime<Utc>,
        end_day_utc: DateTime<Utc>,
        user_id: Option<&str>,
        user_ids: Option<&[String]>,
    ) -> Result<StoredUsageAuditSummary, DataLayerError> {
        if start_day_utc >= end_day_utc {
            return Ok(StoredUsageAuditSummary::default());
        }

        let mut builder = daily_audit_summary_query(start_day_utc, end_day_utc, user_id, user_ids);
        let row = builder
            .build()
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?;
        decode_usage_audit_summary_row(&row)
    }

    pub(in crate::usage) async fn summarize_usage_audits_raw(
        &self,
        query: &UsageAuditSummaryQuery,
    ) -> Result<StoredUsageAuditSummary, DataLayerError> {
        let created_from_unix_secs = query.created_from_unix_secs;
        let created_until_unix_secs = query.created_until_unix_secs;
        let user_id = query.user_id.as_deref();
        let user_ids = query.user_ids.as_deref();
        let provider_names = query.provider_names.as_deref();
        let provider_name = query.provider_name.as_deref();
        let model = query.model.as_deref();
        if created_from_unix_secs >= created_until_unix_secs {
            return Ok(StoredUsageAuditSummary::default());
        }

        let mut builder = QueryBuilder::<Postgres>::new(
            r#"
SELECT
  COUNT(*)::BIGINT AS total_requests,
  COALESCE(SUM(GREATEST(COALESCE("usage".input_tokens, 0), 0)), 0)::BIGINT AS input_tokens,
  COALESCE(SUM(GREATEST(COALESCE("usage".output_tokens, 0), 0)), 0)::BIGINT AS output_tokens,
  COALESCE(SUM(GREATEST(COALESCE("usage".total_tokens, 0), 0)), 0)::BIGINT AS recorded_total_tokens,
  COALESCE(SUM(GREATEST(COALESCE("usage".cache_creation_input_tokens, 0), 0)), 0)::BIGINT
    AS cache_creation_tokens,
  COALESCE(SUM(GREATEST(COALESCE("usage".cache_creation_input_tokens_5m, 0), 0)), 0)::BIGINT
    AS cache_creation_ephemeral_5m_tokens,
  COALESCE(SUM(GREATEST(COALESCE("usage".cache_creation_input_tokens_1h, 0), 0)), 0)::BIGINT
    AS cache_creation_ephemeral_1h_tokens,
  COALESCE(SUM(GREATEST(COALESCE("usage".cache_read_input_tokens, 0), 0)), 0)::BIGINT
    AS cache_read_tokens,
  COALESCE(SUM(COALESCE(CAST("usage".total_cost_usd AS DOUBLE PRECISION), 0)), 0)
    AS total_cost_usd,
  COALESCE(SUM(COALESCE(CAST("usage".actual_total_cost_usd AS DOUBLE PRECISION), 0)), 0)
    AS actual_total_cost_usd,
  COALESCE(SUM(COALESCE(CAST("usage".cache_creation_cost_usd AS DOUBLE PRECISION), 0)), 0)
    AS cache_creation_cost_usd,
  COALESCE(SUM(COALESCE(CAST("usage".cache_read_cost_usd AS DOUBLE PRECISION), 0)), 0)
    AS cache_read_cost_usd,
  COALESCE(SUM(GREATEST(COALESCE("usage".response_time_ms, 0), 0)::DOUBLE PRECISION), 0)
    AS total_response_time_ms,
  COALESCE(SUM(
    CASE
      WHEN COALESCE("usage".status_code, 0) >= 400 OR "usage".error_message IS NOT NULL THEN 1
      ELSE 0
    END
  ), 0)::BIGINT AS error_requests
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
        push_usage_user_scope(&mut builder, "\"usage\".user_id", user_id, user_ids);
        if let Some(names) = provider_names {
            builder
                .push(" AND \"usage\".provider_name = ANY(")
                .push_bind(names.to_vec())
                .push("::text[])");
        }
        if let Some(provider_name) = provider_name {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
            builder
                .push("\"usage\".provider_name = ")
                .push_bind(provider_name.to_string());
        }
        if let Some(model) = model {
            builder.push(if has_where { " AND " } else { " WHERE " });
            builder
                .push("\"usage\".model = ")
                .push_bind(model.to_string());
        }

        let row = builder
            .build()
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?;
        decode_usage_audit_summary_row(&row)
    }

    pub async fn summarize_usage_audits(
        &self,
        query: &UsageAuditSummaryQuery,
    ) -> Result<StoredUsageAuditSummary, DataLayerError> {
        // Provider rollups lack cache-cost/error detail required by this response.
        // Keep these scopes on canonical facts rather than inventing missing daily totals.
        if query.provider_names.is_some() || query.provider_name.is_some() || query.model.is_some()
        {
            return self.summarize_usage_audits_raw(query).await;
        }
        let Some(cutoff_utc) = self.read_stats_daily_cutoff_date().await? else {
            return self.summarize_usage_audits_raw(query).await;
        };

        let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
        let end_utc = dashboard_unix_secs_to_utc(query.created_until_unix_secs);
        let split = split_dashboard_daily_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self.summarize_usage_audits_raw(query).await;
        };

        let mut summary = StoredUsageAuditSummary::default();
        if let Some((raw_start, raw_end)) = split.raw_leading {
            absorb_usage_audit_summary(
                &mut summary,
                self.summarize_usage_audits_raw(&UsageAuditSummaryQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                    ..query.clone()
                })
                .await?,
            );
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            absorb_usage_audit_summary(
                &mut summary,
                self.summarize_usage_audits_from_daily_aggregates(
                    aggregate_start,
                    aggregate_end,
                    query.user_id.as_deref(),
                    query.user_ids.as_deref(),
                )
                .await?,
            );
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            absorb_usage_audit_summary(
                &mut summary,
                self.summarize_usage_audits_raw(&UsageAuditSummaryQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                    ..query.clone()
                })
                .await?,
            );
        }

        Ok(summary)
    }
}
