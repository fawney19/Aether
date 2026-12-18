use super::filters::push_postgres_usage_excluded_status_codes;
use super::windows::{
    dashboard_unix_secs_to_utc, dashboard_utc_to_unix_secs, split_dashboard_daily_aggregate_range,
};
use crate::error::SqlxResultExt;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    StoredUsageBreakdownSummaryRow, StoredUsageHealthTimelineRow, UsageBreakdownGroupBy,
    UsageBreakdownSummaryQuery, UsageHealthTimelineGroupBy, UsageHealthTimelineQuery,
};
use aether_data_contracts::DataLayerError;
use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use sqlx::postgres::PgRow;
use sqlx::{Postgres, QueryBuilder, Row};
use std::collections::BTreeMap;

/// 构建健康监控时间线条（History 状态条）的分段聚合 SQL。
///
/// 抽成独立函数是为了能在没有真实数据库的环境里断言生成的 SQL 结构
/// （本仓库的 PostgreSQL 集成测试需要 AETHER_TEST_DATABASE_URL，默认不执行）。
///
/// Note: 为什么必须走库内全窗口聚合、放弃了哪些替代方案，见 `.agents/notes/implemented/bug-fix/2026-10-09-model-health-history-timeline-truncated-sample.md`。
///
/// 关键点：
/// - 与 `summarize_usage_breakdown_raw` 使用同一张 `usage_billing_facts` 视图，
///   并复用同样的 `status`/`provider_name` 过滤与成功判定表达式，保证时间线条
///   与卡片头部的请求数、可用率可以逐字对账。
/// - 分桶（`FLOOR(偏移秒 / 分段宽度)`）在数据库侧完成，因此不受事件样本条数影响。
pub(in crate::usage) fn build_usage_health_timeline_query(
    query: &UsageHealthTimelineQuery,
) -> Option<QueryBuilder<'static, Postgres>> {
    if query.segments == 0 || query.created_from_unix_secs >= query.created_until_unix_secs {
        return None;
    }
    if query.group_values.is_empty() {
        return None;
    }

    let group_key_expr = match query.group_by {
        UsageHealthTimelineGroupBy::Model => "\"usage\".model",
        UsageHealthTimelineGroupBy::Provider => "\"usage\".provider_name",
        UsageHealthTimelineGroupBy::ApiFormat => "\"usage\".api_format",
    };
    let segments_i64 = i64::from(query.segments);
    let width_secs = (query.created_until_unix_secs - query.created_from_unix_secs) as f64
        / f64::from(query.segments);

    let mut builder = QueryBuilder::<Postgres>::new("WITH filtered_usage AS ( SELECT ");
    builder.push(group_key_expr).push(" AS group_key, ");
    // 分段序号：先算出事件相对窗口起点的秒偏移，再按分段宽度向下取整；
    // 最后夹取到 [0, segments-1]，避免浮点边界让事件落到窗口外。
    builder
        .push("GREATEST(0, LEAST(FLOOR(EXTRACT(EPOCH FROM (\"usage\".created_at - TO_TIMESTAMP(");
    builder.push_bind(query.created_from_unix_secs as f64);
    builder.push("::double precision))) / ");
    builder.push_bind(width_secs);
    builder.push(")::bigint, ");
    builder.push_bind(segments_i64 - 1);
    builder.push(")) AS segment_idx, ");
    builder.push(
        r#"
    CASE
      WHEN "usage".status <> 'failed'
           AND ("usage".status_code IS NULL OR "usage".status_code < 400)
           AND "usage".error_message IS NULL
      THEN 1
      ELSE 0
    END AS success_flag,
    CASE
      WHEN "usage".response_time_ms IS NOT NULL
      THEN GREATEST(COALESCE("usage".response_time_ms, 0), 0)::DOUBLE PRECISION
      ELSE 0
    END AS response_time_ms,
    CASE WHEN "usage".response_time_ms IS NOT NULL THEN 1 ELSE 0 END AS response_time_sample,
    CASE
      WHEN "usage".first_byte_time_ms IS NOT NULL
      THEN GREATEST(COALESCE("usage".first_byte_time_ms, 0), 0)::DOUBLE PRECISION
      ELSE 0
    END AS first_byte_time_ms,
    CASE WHEN "usage".first_byte_time_ms IS NOT NULL THEN 1 ELSE 0 END AS first_byte_time_sample,
    GREATEST(COALESCE("usage".output_tokens, 0), 0)::BIGINT AS output_tokens
  FROM usage_billing_facts AS "usage"
 WHERE "#,
    );
    builder
        .push("\"usage\".created_at >= TO_TIMESTAMP(")
        .push_bind(query.created_from_unix_secs as f64)
        .push("::double precision)");
    builder
        .push(" AND \"usage\".created_at < TO_TIMESTAMP(")
        .push_bind(query.created_until_unix_secs as f64)
        .push("::double precision)");
    // 与 summarize_usage_breakdown_raw 保持逐字一致的排除条件。
    builder.push(" AND \"usage\".status NOT IN ('pending', 'streaming')");
    builder.push(" AND \"usage\".provider_name NOT IN ('unknown', 'pending')");
    // ApiFormat 维度需要排除空格式，与 breakdown 的 filtered_extra_where 一致。
    if matches!(query.group_by, UsageHealthTimelineGroupBy::ApiFormat) {
        builder.push(" AND \"usage\".api_format IS NOT NULL");
    }
    if let Some(provider_name) = query.provider_name.as_deref() {
        builder.push(" AND \"usage\".provider_name = ");
        builder.push_bind(provider_name.to_string());
    }
    if let Some(model) = query.model.as_deref() {
        builder.push(" AND \"usage\".model = ");
        builder.push_bind(model.to_string());
    }
    if let Some(api_format) = query.api_format.as_deref() {
        builder.push(" AND \"usage\".api_format = ");
        builder.push_bind(api_format.to_string());
    }
    builder.push(" AND ");
    builder.push(group_key_expr);
    builder.push(" = ANY(");
    builder.push_bind(query.group_values.clone());
    builder.push(")");
    let mut has_where = true;
    push_postgres_usage_excluded_status_codes(
        &mut builder,
        &mut has_where,
        &query.exclude_status_codes,
    );
    builder.push(
        r#"
)
SELECT
  group_key,
  segment_idx,
  COUNT(*)::BIGINT AS request_count,
  COALESCE(SUM(success_flag), 0)::BIGINT AS success_count,
  COALESCE(SUM(response_time_ms), 0) AS response_time_sum_ms,
  COALESCE(SUM(response_time_sample), 0)::BIGINT AS response_time_samples,
  COALESCE(SUM(first_byte_time_ms), 0) AS first_byte_sum_ms,
  COALESCE(SUM(first_byte_time_sample), 0)::BIGINT AS first_byte_samples,
  COALESCE(SUM(output_tokens), 0)::BIGINT AS output_tokens
FROM filtered_usage
GROUP BY group_key, segment_idx
"#,
    );
    Some(builder)
}

fn absorb_usage_breakdown_rows(
    target: &mut BTreeMap<String, StoredUsageBreakdownSummaryRow>,
    rows: Vec<StoredUsageBreakdownSummaryRow>,
) {
    for row in rows {
        let group_key = row.group_key.clone();
        let entry =
            target
                .entry(group_key.clone())
                .or_insert_with(|| StoredUsageBreakdownSummaryRow {
                    group_key,
                    ..Default::default()
                });
        entry.request_count = entry.request_count.saturating_add(row.request_count);
        entry.input_tokens = entry.input_tokens.saturating_add(row.input_tokens);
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
        entry.success_count = entry.success_count.saturating_add(row.success_count);
        entry.response_time_sum_ms += row.response_time_sum_ms;
        entry.response_time_samples = entry
            .response_time_samples
            .saturating_add(row.response_time_samples);
        entry.overall_response_time_sum_ms += row.overall_response_time_sum_ms;
        entry.overall_response_time_samples = entry
            .overall_response_time_samples
            .saturating_add(row.overall_response_time_samples);
    }
}

fn finalize_usage_breakdown_rows(
    grouped: BTreeMap<String, StoredUsageBreakdownSummaryRow>,
) -> Vec<StoredUsageBreakdownSummaryRow> {
    let mut items = grouped.into_values().collect::<Vec<_>>();
    items.sort_by(|left, right| {
        right
            .request_count
            .cmp(&left.request_count)
            .then_with(|| left.group_key.cmp(&right.group_key))
    });
    items
}

fn decode_usage_breakdown_summary_row(
    row: &PgRow,
) -> Result<StoredUsageBreakdownSummaryRow, DataLayerError> {
    Ok(StoredUsageBreakdownSummaryRow {
        group_key: row.try_get::<String, _>("group_key").map_postgres_err()?,
        request_count: row
            .try_get::<i64, _>("request_count")
            .map_postgres_err()?
            .max(0) as u64,
        input_tokens: row
            .try_get::<i64, _>("input_tokens")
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
        success_count: row
            .try_get::<i64, _>("success_count")
            .map_postgres_err()?
            .max(0) as u64,
        response_time_sum_ms: row
            .try_get::<f64, _>("response_time_sum_ms")
            .map_postgres_err()?,
        response_time_samples: row
            .try_get::<i64, _>("response_time_samples")
            .map_postgres_err()?
            .max(0) as u64,
        overall_response_time_sum_ms: row
            .try_get::<f64, _>("overall_response_time_sum_ms")
            .map_postgres_err()?,
        overall_response_time_samples: row
            .try_get::<i64, _>("overall_response_time_samples")
            .map_postgres_err()?
            .max(0) as u64,
    })
}

impl SqlxUsageReadRepository {
    pub(in crate::usage) async fn summarize_usage_breakdown_from_daily_aggregates(
        &self,
        start_day_utc: DateTime<Utc>,
        end_day_utc: DateTime<Utc>,
        user_id: &str,
        group_by: UsageBreakdownGroupBy,
    ) -> Result<Vec<StoredUsageBreakdownSummaryRow>, DataLayerError> {
        if start_day_utc >= end_day_utc {
            return Ok(Vec::new());
        }

        let (table_name, group_column) = match group_by {
            UsageBreakdownGroupBy::Model => ("stats_user_daily_model", "model"),
            UsageBreakdownGroupBy::Provider => ("stats_user_daily_provider", "provider_name"),
            UsageBreakdownGroupBy::ApiFormat => ("stats_user_daily_api_format", "api_format"),
        };
        let sql = format!(
            r#"
SELECT
  {group_column} AS group_key,
  COALESCE(SUM(total_requests), 0)::BIGINT AS request_count,
  COALESCE(SUM(input_tokens), 0)::BIGINT AS input_tokens,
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
  COALESCE(SUM(success_requests), 0)::BIGINT AS success_count,
  COALESCE(SUM(successful_response_time_sum_ms), 0) AS response_time_sum_ms,
  COALESCE(SUM(successful_response_time_samples), 0)::BIGINT AS response_time_samples,
  COALESCE(SUM(response_time_sum_ms), 0) AS overall_response_time_sum_ms,
  COALESCE(SUM(response_time_samples), 0)::BIGINT AS overall_response_time_samples
FROM {table_name}
WHERE user_id = $1
  AND date >= $2
  AND date < $3
GROUP BY {group_column}
ORDER BY request_count DESC, group_key ASC
"#,
        );

        let mut rows = sqlx::query(&sql)
            .bind(user_id)
            .bind(start_day_utc)
            .bind(end_day_utc)
            .fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(decode_usage_breakdown_summary_row(&row)?);
        }
        Ok(items)
    }

    pub(in crate::usage) async fn summarize_usage_breakdown_raw(
        &self,
        query: &UsageBreakdownSummaryQuery,
    ) -> Result<Vec<StoredUsageBreakdownSummaryRow>, DataLayerError> {
        let (group_key_expr, filtered_extra_where) = match query.group_by {
            UsageBreakdownGroupBy::Model => ("\"usage\".model", ""),
            UsageBreakdownGroupBy::Provider => ("\"usage\".provider_name", ""),
            UsageBreakdownGroupBy::ApiFormat => (
                "\"usage\".api_format",
                " AND \"usage\".api_format IS NOT NULL",
            ),
        };

        let mut builder = QueryBuilder::<Postgres>::new(&format!(
            r#"
WITH filtered_usage AS (
  SELECT
    {group_key_expr} AS group_key,
    GREATEST(COALESCE("usage".input_tokens, 0), 0) AS input_tokens,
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
    CASE
      WHEN "usage".status <> 'failed'
           AND ("usage".status_code IS NULL OR "usage".status_code < 400)
           AND "usage".error_message IS NULL
      THEN 1
      ELSE 0
    END AS success_flag,
    CASE
      WHEN "usage".response_time_ms IS NOT NULL
      THEN GREATEST(COALESCE("usage".response_time_ms, 0), 0)::DOUBLE PRECISION
      ELSE 0
    END AS response_time_ms,
    CASE
      WHEN "usage".response_time_ms IS NOT NULL
      THEN 1
      ELSE 0
    END AS response_time_samples,
    CASE
      WHEN "usage".status <> 'failed'
           AND ("usage".status_code IS NULL OR "usage".status_code < 400)
           AND "usage".error_message IS NULL
           AND "usage".response_time_ms IS NOT NULL
      THEN GREATEST(COALESCE("usage".response_time_ms, 0), 0)::DOUBLE PRECISION
      ELSE 0
    END AS successful_response_time_ms,
    CASE
      WHEN "usage".status <> 'failed'
           AND ("usage".status_code IS NULL OR "usage".status_code < 400)
           AND "usage".error_message IS NULL
           AND "usage".response_time_ms IS NOT NULL
      THEN 1
      ELSE 0
    END AS successful_response_time_samples
  FROM usage_billing_facts AS "usage"
"#,
        ));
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
        if let Some(provider_name) = query.provider_name.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            builder
                .push("\"usage\".provider_name = ")
                .push_bind(provider_name.to_string());
        }
        if let Some(model) = query.model.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            builder
                .push("\"usage\".model = ")
                .push_bind(model.to_string());
        }
        if let Some(api_format) = query.api_format.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            builder
                .push("\"usage\".api_format = ")
                .push_bind(api_format.to_string());
        }
        push_postgres_usage_excluded_status_codes(
            &mut builder,
            &mut has_where,
            &query.exclude_status_codes,
        );
        builder.push(filtered_extra_where);
        builder.push(
            r#"
),
normalized_usage AS (
  SELECT
    group_key,
    input_tokens,
    effective_input_tokens,
    total_tokens,
    output_tokens,
    total_input_context,
    cache_creation_tokens,
    cache_creation_ephemeral_5m_tokens,
    cache_creation_ephemeral_1h_tokens,
    cache_read_tokens,
    total_cost_usd,
    actual_total_cost_usd,
    success_flag,
    response_time_ms,
    response_time_samples,
    successful_response_time_ms,
    successful_response_time_samples
  FROM filtered_usage
)
SELECT
  group_key,
  COUNT(*)::BIGINT AS request_count,
  COALESCE(SUM(input_tokens), 0)::BIGINT AS input_tokens,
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
  COALESCE(SUM(success_flag), 0)::BIGINT AS success_count,
  COALESCE(SUM(successful_response_time_ms), 0) AS response_time_sum_ms,
  COALESCE(SUM(successful_response_time_samples), 0)::BIGINT AS response_time_samples,
  COALESCE(SUM(response_time_ms), 0) AS overall_response_time_sum_ms,
  COALESCE(SUM(response_time_samples), 0)::BIGINT AS overall_response_time_samples
FROM normalized_usage
GROUP BY group_key
ORDER BY request_count DESC, group_key ASC
"#,
        );

        let mut rows = builder.build().fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(decode_usage_breakdown_summary_row(&row)?);
        }
        Ok(items)
    }

    /// 按时间分段聚合健康监控时间线条（History 状态条）。
    ///
    /// 这里与 `summarize_usage_breakdown_raw` 使用同一张 `usage_billing_facts` 视图、
    /// 同一套过滤条件与成功判定表达式，保证"时间线条"与卡片头部的请求数/可用率同源可对账；
    /// 分桶在数据库侧完成，因此不会因为内存样本被 LIMIT 截断而丢失历史时段。
    pub async fn aggregate_usage_health_timeline(
        &self,
        query: &UsageHealthTimelineQuery,
    ) -> Result<Vec<StoredUsageHealthTimelineRow>, DataLayerError> {
        let Some(mut builder) = build_usage_health_timeline_query(query) else {
            return Ok(Vec::new());
        };

        let mut rows = builder.build().fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            let raw_segment_idx = row.try_get::<i64, _>("segment_idx").map_postgres_err()?;
            items.push(StoredUsageHealthTimelineRow {
                group_key: row.try_get("group_key").map_postgres_err()?,
                segment_idx: u32::try_from(raw_segment_idx.max(0)).unwrap_or(u32::MAX),
                request_count: row
                    .try_get::<i64, _>("request_count")
                    .map_postgres_err()?
                    .max(0) as u64,
                success_count: row
                    .try_get::<i64, _>("success_count")
                    .map_postgres_err()?
                    .max(0) as u64,
                response_time_sum_ms: row.try_get("response_time_sum_ms").map_postgres_err()?,
                response_time_samples: row
                    .try_get::<i64, _>("response_time_samples")
                    .map_postgres_err()?
                    .max(0) as u64,
                first_byte_sum_ms: row.try_get("first_byte_sum_ms").map_postgres_err()?,
                first_byte_samples: row
                    .try_get::<i64, _>("first_byte_samples")
                    .map_postgres_err()?
                    .max(0) as u64,
                output_tokens: row
                    .try_get::<i64, _>("output_tokens")
                    .map_postgres_err()?
                    .max(0) as u64,
            });
        }
        Ok(items)
    }

    pub async fn summarize_usage_breakdown(
        &self,
        query: &UsageBreakdownSummaryQuery,
    ) -> Result<Vec<StoredUsageBreakdownSummaryRow>, DataLayerError> {
        if !query.exclude_status_codes.is_empty() {
            return self.summarize_usage_breakdown_raw(query).await;
        }
        if query.provider_name.is_some() {
            return self.summarize_usage_breakdown_raw(query).await;
        }
        if query.model.is_some() {
            return self.summarize_usage_breakdown_raw(query).await;
        }
        if query.api_format.is_some() {
            return self.summarize_usage_breakdown_raw(query).await;
        }
        let Some(user_id) = query.user_id.as_deref() else {
            return self.summarize_usage_breakdown_raw(query).await;
        };
        let Some(cutoff_utc) = self.read_stats_daily_cutoff_date().await? else {
            return self.summarize_usage_breakdown_raw(query).await;
        };

        let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
        let end_utc = dashboard_unix_secs_to_utc(query.created_until_unix_secs);
        let split = split_dashboard_daily_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self.summarize_usage_breakdown_raw(query).await;
        };

        let mut grouped = BTreeMap::<String, StoredUsageBreakdownSummaryRow>::new();
        if let Some((raw_start, raw_end)) = split.raw_leading {
            let raw = self
                .summarize_usage_breakdown_raw(&UsageBreakdownSummaryQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                    user_id: Some(user_id.to_string()),
                    provider_name: None,
                    model: None,
                    api_format: None,
                    exclude_status_codes: query.exclude_status_codes.clone(),
                    group_by: query.group_by,
                })
                .await?;
            absorb_usage_breakdown_rows(&mut grouped, raw);
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            let aggregate = self
                .summarize_usage_breakdown_from_daily_aggregates(
                    aggregate_start,
                    aggregate_end,
                    user_id,
                    query.group_by,
                )
                .await?;
            absorb_usage_breakdown_rows(&mut grouped, aggregate);
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            let raw = self
                .summarize_usage_breakdown_raw(&UsageBreakdownSummaryQuery {
                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                    user_id: Some(user_id.to_string()),
                    provider_name: None,
                    model: None,
                    api_format: None,
                    exclude_status_codes: query.exclude_status_codes.clone(),
                    group_by: query.group_by,
                })
                .await?;
            absorb_usage_breakdown_rows(&mut grouped, raw);
        }

        Ok(finalize_usage_breakdown_rows(grouped))
    }
}
