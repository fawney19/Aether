use super::identity::{
    USAGE_PROVIDER_IDENTITY_FILTER_SQL, USAGE_PROVIDER_IDENTITY_JOIN_SQL,
    USAGE_PROVIDER_IDENTITY_SOURCE_SQL, USAGE_RAW_PROVIDER_DISPLAY_NAME_SQL,
    USAGE_RAW_PROVIDER_GROUP_KEY_SQL, USAGE_RESOLVED_PROVIDER_DISPLAY_NAME_SQL,
    USAGE_RESOLVED_PROVIDER_GROUP_KEY_SQL,
};
use super::windows::{
    dashboard_unix_secs_to_utc, dashboard_utc_to_unix_secs, split_dashboard_daily_aggregate_range,
};
use crate::error::SqlxResultExt;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    StoredUsageAuditAggregation, UsageAuditAggregationGroupBy, UsageAuditAggregationQuery,
};
use aether_data_contracts::DataLayerError;
use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use sqlx::postgres::PgRow;
use sqlx::Row;
use std::collections::BTreeMap;

pub(in crate::usage) fn absorb_usage_audit_aggregation_rows(
    target: &mut BTreeMap<String, StoredUsageAuditAggregation>,
    rows: Vec<StoredUsageAuditAggregation>,
) {
    for row in rows {
        let group_key = row.group_key.clone();
        let entry =
            target
                .entry(group_key.clone())
                .or_insert_with(|| StoredUsageAuditAggregation {
                    group_key,
                    display_name: row.display_name.clone(),
                    secondary_name: row.secondary_name.clone(),
                    request_count: 0,
                    total_tokens: 0,
                    output_tokens: 0,
                    effective_input_tokens: 0,
                    total_input_context: 0,
                    cache_creation_tokens: 0,
                    cache_creation_ephemeral_5m_tokens: 0,
                    cache_creation_ephemeral_1h_tokens: 0,
                    cache_read_tokens: 0,
                    total_cost_usd: 0.0,
                    actual_total_cost_usd: 0.0,
                    avg_response_time_ms: None,
                    success_count: row.success_count.map(|_| 0),
                });

        if entry.display_name.is_none() {
            entry.display_name = row.display_name;
        }
        if entry.secondary_name.is_none() {
            entry.secondary_name = row.secondary_name;
        }

        let existing_request_count = entry.request_count;
        let next_request_count = row.request_count;
        entry.request_count = entry.request_count.saturating_add(row.request_count);
        entry.total_tokens = entry.total_tokens.saturating_add(row.total_tokens);
        entry.output_tokens = entry.output_tokens.saturating_add(row.output_tokens);
        entry.effective_input_tokens = entry
            .effective_input_tokens
            .saturating_add(row.effective_input_tokens);
        entry.total_input_context = entry
            .total_input_context
            .saturating_add(row.total_input_context);
        entry.cache_creation_tokens = entry
            .cache_creation_tokens
            .saturating_add(row.cache_creation_tokens);
        entry.cache_creation_ephemeral_5m_tokens = entry
            .cache_creation_ephemeral_5m_tokens
            .saturating_add(row.cache_creation_ephemeral_5m_tokens);
        entry.cache_creation_ephemeral_1h_tokens = entry
            .cache_creation_ephemeral_1h_tokens
            .saturating_add(row.cache_creation_ephemeral_1h_tokens);
        entry.cache_read_tokens = entry
            .cache_read_tokens
            .saturating_add(row.cache_read_tokens);
        entry.total_cost_usd += row.total_cost_usd;
        entry.actual_total_cost_usd += row.actual_total_cost_usd;
        entry.success_count = match (entry.success_count, row.success_count) {
            (Some(left), Some(right)) => Some(left.saturating_add(right)),
            (Some(left), None) => Some(left),
            (None, Some(right)) => Some(right),
            (None, None) => None,
        };
        entry.avg_response_time_ms = match (entry.avg_response_time_ms, row.avg_response_time_ms) {
            (Some(left), Some(right)) if entry.request_count > 0 => Some(
                ((left * existing_request_count as f64) + (right * next_request_count as f64))
                    / entry.request_count as f64,
            ),
            (Some(left), _) => Some(left),
            (None, Some(right)) => Some(right),
            (None, None) => None,
        };
    }
}

fn finalize_usage_audit_aggregation_rows(
    grouped: BTreeMap<String, StoredUsageAuditAggregation>,
    limit: usize,
) -> Vec<StoredUsageAuditAggregation> {
    let mut items = grouped.into_values().collect::<Vec<_>>();
    items.sort_by(|left, right| {
        right
            .request_count
            .cmp(&left.request_count)
            .then_with(|| left.group_key.cmp(&right.group_key))
    });
    items.truncate(limit);
    items
}

fn decode_usage_audit_aggregation_row(
    row: &PgRow,
) -> Result<StoredUsageAuditAggregation, DataLayerError> {
    Ok(StoredUsageAuditAggregation {
        group_key: row.try_get::<String, _>("group_key").map_postgres_err()?,
        display_name: row
            .try_get::<Option<String>, _>("display_name")
            .map_postgres_err()?,
        secondary_name: row
            .try_get::<Option<String>, _>("secondary_name")
            .map_postgres_err()?,
        request_count: row
            .try_get::<i64, _>("request_count")
            .map_postgres_err()?
            .max(0) as u64,
        total_tokens: row
            .try_get::<i64, _>("total_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        output_tokens: row
            .try_get::<i64, _>("output_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        effective_input_tokens: row
            .try_get::<i64, _>("effective_input_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        total_input_context: row
            .try_get::<i64, _>("total_input_context")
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
        avg_response_time_ms: row
            .try_get::<Option<f64>, _>("avg_response_time_ms")
            .map_postgres_err()?,
        success_count: row
            .try_get::<Option<i64>, _>("success_count")
            .map_postgres_err()?
            .map(|value| value.max(0) as u64),
    })
}

pub(in crate::usage) struct UsageAuditAggregationSqlFragments {
    pub(in crate::usage) provider_identity_join: &'static str,
    pub(in crate::usage) provider_group_key_expr: &'static str,
    pub(in crate::usage) provider_display_name_expr: &'static str,
    pub(in crate::usage) filtered_extra_where: &'static str,
    pub(in crate::usage) group_key_expr: &'static str,
    pub(in crate::usage) display_name_expr: &'static str,
    pub(in crate::usage) secondary_name_expr: &'static str,
    pub(in crate::usage) aggregate_display_name_expr: &'static str,
    pub(in crate::usage) aggregate_secondary_name_expr: &'static str,
    pub(in crate::usage) avg_response_time_expr: &'static str,
    pub(in crate::usage) success_count_expr: &'static str,
}

fn usage_audit_aggregation_sql_fragments(
    group_by: UsageAuditAggregationGroupBy,
) -> UsageAuditAggregationSqlFragments {
    match group_by {
        UsageAuditAggregationGroupBy::Model => UsageAuditAggregationSqlFragments {
            provider_identity_join: "",
            provider_group_key_expr: USAGE_RAW_PROVIDER_GROUP_KEY_SQL,
            provider_display_name_expr: USAGE_RAW_PROVIDER_DISPLAY_NAME_SQL,
            filtered_extra_where: "",
            group_key_expr: "model",
            display_name_expr: "NULL::varchar",
            secondary_name_expr: "NULL::varchar",
            aggregate_display_name_expr: "NULL::varchar",
            aggregate_secondary_name_expr: "NULL::varchar",
            avg_response_time_expr: "NULL::DOUBLE PRECISION",
            success_count_expr: "NULL::BIGINT",
        },
        UsageAuditAggregationGroupBy::Provider => UsageAuditAggregationSqlFragments {
            provider_identity_join: USAGE_PROVIDER_IDENTITY_JOIN_SQL,
            provider_group_key_expr: USAGE_RESOLVED_PROVIDER_GROUP_KEY_SQL,
            provider_display_name_expr: USAGE_RESOLVED_PROVIDER_DISPLAY_NAME_SQL,
            filtered_extra_where: "",
            group_key_expr: "provider_group_key",
            display_name_expr: "provider_display_name",
            secondary_name_expr: "provider_identity_source",
            aggregate_display_name_expr: "MAX(display_name)",
            aggregate_secondary_name_expr: "CASE WHEN COUNT(*) FILTER (WHERE secondary_name = 'provider_id') > 0 THEN 'provider_id' WHEN COUNT(*) FILTER (WHERE secondary_name = 'legacy_name') > 0 THEN 'legacy_name' ELSE NULL END",
            avg_response_time_expr: "AVG(response_time_ms::DOUBLE PRECISION)",
            success_count_expr: "COALESCE(SUM(success_flag), 0)::BIGINT",
        },
        UsageAuditAggregationGroupBy::ApiFormat => UsageAuditAggregationSqlFragments {
            provider_identity_join: "",
            provider_group_key_expr: USAGE_RAW_PROVIDER_GROUP_KEY_SQL,
            provider_display_name_expr: USAGE_RAW_PROVIDER_DISPLAY_NAME_SQL,
            filtered_extra_where: "",
            group_key_expr: "api_format_group_key",
            display_name_expr: "NULL::varchar",
            secondary_name_expr: "NULL::varchar",
            aggregate_display_name_expr: "NULL::varchar",
            aggregate_secondary_name_expr: "NULL::varchar",
            avg_response_time_expr: "AVG(response_time_ms::DOUBLE PRECISION)",
            success_count_expr: "NULL::BIGINT",
        },
        UsageAuditAggregationGroupBy::User => UsageAuditAggregationSqlFragments {
            provider_identity_join: "",
            provider_group_key_expr: USAGE_RAW_PROVIDER_GROUP_KEY_SQL,
            provider_display_name_expr: USAGE_RAW_PROVIDER_DISPLAY_NAME_SQL,
            filtered_extra_where: " AND \"usage\".user_id IS NOT NULL",
            group_key_expr: "user_id",
            display_name_expr: "NULL::varchar",
            secondary_name_expr: "NULL::varchar",
            aggregate_display_name_expr: "NULL::varchar",
            aggregate_secondary_name_expr: "NULL::varchar",
            avg_response_time_expr: "NULL::DOUBLE PRECISION",
            success_count_expr: "NULL::BIGINT",
        },
    }
}

impl SqlxUsageReadRepository {
    pub(in crate::usage) async fn aggregate_usage_audits_from_daily_aggregates(
        &self,
        start_day_utc: DateTime<Utc>,
        end_day_utc: DateTime<Utc>,
        group_by: UsageAuditAggregationGroupBy,
    ) -> Result<Vec<StoredUsageAuditAggregation>, DataLayerError> {
        if start_day_utc >= end_day_utc {
            return Ok(Vec::new());
        }

        let (
            table_name,
            group_column,
            display_name_expr,
            avg_response_time_expr,
            success_count_expr,
            join_clause,
        ) = match group_by {
            UsageAuditAggregationGroupBy::Model => (
                "stats_user_daily_model",
                "model",
                "NULL::varchar",
                "NULL::DOUBLE PRECISION",
                "NULL::BIGINT",
                "",
            ),
            UsageAuditAggregationGroupBy::Provider => (
                "stats_user_daily_provider",
                "provider_name",
                "MAX(provider_name)",
                "CASE WHEN COALESCE(SUM(response_time_samples), 0) > 0 THEN COALESCE(SUM(response_time_sum_ms), 0) / COALESCE(SUM(response_time_samples), 0) ELSE NULL END",
                "COALESCE(SUM(success_requests), 0)::BIGINT",
                "",
            ),
            UsageAuditAggregationGroupBy::ApiFormat => (
                "stats_user_daily_api_format",
                "api_format",
                "NULL::varchar",
                "CASE WHEN COALESCE(SUM(response_time_samples), 0) > 0 THEN COALESCE(SUM(response_time_sum_ms), 0) / COALESCE(SUM(response_time_samples), 0) ELSE NULL END",
                "NULL::BIGINT",
                "",
            ),
            UsageAuditAggregationGroupBy::User => {
                return Ok(Vec::new());
            }
        };

        let provider_extra_where = if matches!(group_by, UsageAuditAggregationGroupBy::Provider) {
            " AND BTRIM(COALESCE(provider_name, '')) <> '' AND lower(BTRIM(COALESCE(provider_name, ''))) NOT IN ('unknown', 'unknow', 'pending')"
        } else {
            ""
        };

        let sql = format!(
            r#"
SELECT
  {group_column} AS group_key,
  {display_name_expr} AS display_name,
  NULL::varchar AS secondary_name,
  COALESCE(SUM(total_requests), 0)::BIGINT AS request_count,
  COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens,
  COALESCE(SUM(output_tokens), 0)::BIGINT AS output_tokens,
  COALESCE(SUM(effective_input_tokens), 0)::BIGINT AS effective_input_tokens,
  COALESCE(SUM(total_input_context), 0)::BIGINT AS total_input_context,
  COALESCE(SUM(cache_creation_tokens), 0)::BIGINT AS cache_creation_tokens,
  COALESCE(SUM(cache_creation_ephemeral_5m_tokens), 0)::BIGINT
    AS cache_creation_ephemeral_5m_tokens,
  COALESCE(SUM(cache_creation_ephemeral_1h_tokens), 0)::BIGINT
    AS cache_creation_ephemeral_1h_tokens,
  COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  COALESCE(SUM(total_cost), 0)::DOUBLE PRECISION AS total_cost_usd,
  COALESCE(SUM(actual_total_cost), 0)::DOUBLE PRECISION AS actual_total_cost_usd,
  {avg_response_time_expr} AS avg_response_time_ms,
  {success_count_expr} AS success_count
FROM {table_name}
{join_clause}
WHERE date >= $1
  AND date < $2
  {provider_extra_where}
GROUP BY {group_column}
ORDER BY request_count DESC, group_key ASC
"#,
            group_column = group_column,
            display_name_expr = display_name_expr,
            avg_response_time_expr = avg_response_time_expr,
            success_count_expr = success_count_expr,
            table_name = table_name,
            join_clause = join_clause,
            provider_extra_where = provider_extra_where,
        );

        let mut rows = sqlx::query(&sql)
            .bind(start_day_utc)
            .bind(end_day_utc)
            .fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(decode_usage_audit_aggregation_row(&row)?);
        }
        Ok(items)
    }

    pub(in crate::usage) async fn aggregate_usage_audits_raw(
        &self,
        query: &UsageAuditAggregationQuery,
    ) -> Result<Vec<StoredUsageAuditAggregation>, DataLayerError> {
        let fragments = usage_audit_aggregation_sql_fragments(query.group_by);
        let provider_extra_where =
            if matches!(query.group_by, UsageAuditAggregationGroupBy::Provider)
                || query.exclude_reserved_provider_labels
            {
                USAGE_PROVIDER_IDENTITY_FILTER_SQL
            } else {
                ""
            };
        let sql = format!(
            r#"
WITH filtered_usage AS (
  SELECT
    "usage".model AS model,
    "usage".user_id AS user_id,
    {provider_group_key_expr} AS provider_group_key,
    {provider_display_name_expr} AS provider_display_name,
    {provider_identity_source_expr} AS provider_identity_source,
    COALESCE("usage".api_format, 'unknown') AS api_format_group_key,
    GREATEST(COALESCE("usage".effective_input_tokens, 0), 0) AS effective_input_tokens,
    GREATEST(COALESCE("usage".output_tokens, 0), 0) AS output_tokens,
    GREATEST(COALESCE("usage".total_tokens, 0), 0) AS total_tokens,
    GREATEST(COALESCE("usage".total_input_context, 0), 0) AS total_input_context,
    GREATEST(COALESCE("usage".cache_creation_input_tokens, 0), 0) AS cache_creation_tokens,
    GREATEST(COALESCE("usage".cache_creation_input_tokens_5m, 0), 0)
      AS cache_creation_ephemeral_5m_tokens,
    GREATEST(COALESCE("usage".cache_creation_input_tokens_1h, 0), 0)
      AS cache_creation_ephemeral_1h_tokens,
    GREATEST(COALESCE("usage".cache_read_input_tokens, 0), 0) AS cache_read_tokens,
    COALESCE(CAST("usage".total_cost_usd AS DOUBLE PRECISION), 0) AS total_cost_usd,
    COALESCE(CAST("usage".actual_total_cost_usd AS DOUBLE PRECISION), 0) AS actual_total_cost_usd,
    GREATEST(COALESCE("usage".response_time_ms, 0), 0) AS response_time_ms,
    CASE
      WHEN "usage".status IN ('completed', 'success', 'ok', 'billed', 'settled')
           AND ("usage".status_code IS NULL OR "usage".status_code < 400)
      THEN 1
      ELSE 0
    END AS success_flag
  FROM usage_billing_facts AS "usage"
{provider_identity_join}
  WHERE "usage".created_at >= TO_TIMESTAMP($1::double precision)
    AND "usage".created_at < TO_TIMESTAMP($2::double precision)
    AND "usage".status NOT IN ('pending', 'streaming')
    {provider_extra_where}
    {filtered_extra_where}
),
normalized_usage AS (
  SELECT
    {group_key_expr} AS group_key,
    {display_name_expr} AS display_name,
    {secondary_name_expr} AS secondary_name,
    total_tokens,
    output_tokens,
    effective_input_tokens,
    total_input_context,
    cache_creation_tokens,
    cache_creation_ephemeral_5m_tokens,
    cache_creation_ephemeral_1h_tokens,
    cache_read_tokens,
    total_cost_usd,
    actual_total_cost_usd,
    response_time_ms,
    success_flag
  FROM filtered_usage
),
aggregated_usage AS (
  SELECT
    group_key,
    {aggregate_display_name_expr} AS display_name,
    {aggregate_secondary_name_expr} AS secondary_name,
    COUNT(*)::BIGINT AS request_count,
    COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens,
    COALESCE(SUM(output_tokens), 0)::BIGINT AS output_tokens,
    COALESCE(SUM(effective_input_tokens), 0)::BIGINT AS effective_input_tokens,
    COALESCE(SUM(total_input_context), 0)::BIGINT AS total_input_context,
    COALESCE(SUM(cache_creation_tokens), 0)::BIGINT AS cache_creation_tokens,
    COALESCE(SUM(cache_creation_ephemeral_5m_tokens), 0)::BIGINT
      AS cache_creation_ephemeral_5m_tokens,
    COALESCE(SUM(cache_creation_ephemeral_1h_tokens), 0)::BIGINT
      AS cache_creation_ephemeral_1h_tokens,
    COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
    COALESCE(SUM(total_cost_usd), 0) AS total_cost_usd,
    COALESCE(SUM(actual_total_cost_usd), 0) AS actual_total_cost_usd,
    {avg_response_time_expr} AS avg_response_time_ms,
    {success_count_expr} AS success_count
  FROM normalized_usage
  GROUP BY group_key
)
SELECT
  group_key,
  display_name,
  secondary_name,
  request_count,
  total_tokens,
  output_tokens,
  effective_input_tokens,
  total_input_context,
  cache_creation_tokens,
  cache_creation_ephemeral_5m_tokens,
  cache_creation_ephemeral_1h_tokens,
  cache_read_tokens,
  total_cost_usd,
  actual_total_cost_usd,
  avg_response_time_ms,
  success_count
FROM aggregated_usage
ORDER BY request_count DESC, group_key ASC
LIMIT $3
"#,
            provider_extra_where = provider_extra_where,
            filtered_extra_where = fragments.filtered_extra_where,
            provider_identity_join = fragments.provider_identity_join,
            provider_group_key_expr = fragments.provider_group_key_expr,
            provider_display_name_expr = fragments.provider_display_name_expr,
            provider_identity_source_expr = USAGE_PROVIDER_IDENTITY_SOURCE_SQL,
            group_key_expr = fragments.group_key_expr,
            display_name_expr = fragments.display_name_expr,
            secondary_name_expr = fragments.secondary_name_expr,
            aggregate_display_name_expr = fragments.aggregate_display_name_expr,
            aggregate_secondary_name_expr = fragments.aggregate_secondary_name_expr,
            avg_response_time_expr = fragments.avg_response_time_expr,
            success_count_expr = fragments.success_count_expr,
        );

        let mut rows = sqlx::query(&sql)
            .bind(query.created_from_unix_secs as f64)
            .bind(query.created_until_unix_secs as f64)
            .bind(i64::try_from(query.limit).map_err(|_| {
                DataLayerError::InvalidInput(format!(
                    "invalid usage aggregation limit: {}",
                    query.limit
                ))
            })?)
            .fetch(&self.pool);

        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(decode_usage_audit_aggregation_row(&row)?);
        }
        Ok(items)
    }

    pub async fn aggregate_usage_audits(
        &self,
        query: &UsageAuditAggregationQuery,
    ) -> Result<Vec<StoredUsageAuditAggregation>, DataLayerError> {
        if matches!(query.group_by, UsageAuditAggregationGroupBy::User) {
            return self.aggregate_usage_audits_raw(query).await;
        }
        if matches!(query.group_by, UsageAuditAggregationGroupBy::Provider) {
            return self.aggregate_usage_audits_raw(query).await;
        }
        if query.exclude_reserved_provider_labels
            && !matches!(query.group_by, UsageAuditAggregationGroupBy::Provider)
        {
            return self.aggregate_usage_audits_raw(query).await;
        }

        let Some(cutoff_utc) = self.read_stats_daily_cutoff_date().await? else {
            return self.aggregate_usage_audits_raw(query).await;
        };
        let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
        let end_utc = dashboard_unix_secs_to_utc(query.created_until_unix_secs);
        let split = split_dashboard_daily_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self.aggregate_usage_audits_raw(query).await;
        };

        let mut grouped = BTreeMap::<String, StoredUsageAuditAggregation>::new();
        let raw_merge_limit = query.limit.max(10_000);
        if let Some((raw_start, raw_end)) = split.raw_leading {
            let raw = self
                .aggregate_usage_audits_raw(&UsageAuditAggregationQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                    group_by: query.group_by,
                    limit: raw_merge_limit,
                    exclude_reserved_provider_labels: query.exclude_reserved_provider_labels,
                })
                .await?;
            absorb_usage_audit_aggregation_rows(&mut grouped, raw);
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            let aggregate = self
                .aggregate_usage_audits_from_daily_aggregates(
                    aggregate_start,
                    aggregate_end,
                    query.group_by,
                )
                .await?;
            absorb_usage_audit_aggregation_rows(&mut grouped, aggregate);
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            let raw = self
                .aggregate_usage_audits_raw(&UsageAuditAggregationQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                    group_by: query.group_by,
                    limit: raw_merge_limit,
                    exclude_reserved_provider_labels: query.exclude_reserved_provider_labels,
                })
                .await?;
            absorb_usage_audit_aggregation_rows(&mut grouped, raw);
        }

        Ok(finalize_usage_audit_aggregation_rows(grouped, query.limit))
    }
}
