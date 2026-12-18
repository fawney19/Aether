use super::filters::push_usage_user_scope;
use super::windows::{
    dashboard_unix_secs_to_utc, dashboard_utc_to_unix_secs, split_dashboard_daily_aggregate_range,
};
use crate::error::SqlxResultExt;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    StoredUsageLeaderboardSummary, UsageLeaderboardGroupBy, UsageLeaderboardQuery,
};
use aether_data_contracts::DataLayerError;
use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use sqlx::postgres::{PgArguments, PgRow};
use sqlx::query::Query;
use sqlx::{PgPool, Postgres, QueryBuilder, Row};
use std::collections::BTreeMap;

fn decode_usage_leaderboard_row(
    row: &PgRow,
) -> Result<StoredUsageLeaderboardSummary, DataLayerError> {
    Ok(StoredUsageLeaderboardSummary {
        group_key: row.try_get::<String, _>("group_key").map_postgres_err()?,
        legacy_name: row
            .try_get::<Option<String>, _>("legacy_name")
            .map_postgres_err()?,
        request_count: row
            .try_get::<i64, _>("request_count")
            .map_postgres_err()?
            .max(0) as u64,
        total_tokens: row
            .try_get::<i64, _>("total_tokens")
            .map_postgres_err()?
            .max(0) as u64,
        total_cost_usd: row.try_get::<f64, _>("total_cost_usd").map_postgres_err()?,
    })
}

fn absorb_usage_leaderboard_rows(
    target: &mut BTreeMap<String, StoredUsageLeaderboardSummary>,
    rows: Vec<StoredUsageLeaderboardSummary>,
) {
    for row in rows {
        let entry =
            target
                .entry(row.group_key.clone())
                .or_insert_with(|| StoredUsageLeaderboardSummary {
                    group_key: row.group_key.clone(),
                    ..Default::default()
                });
        if entry.legacy_name.is_none() {
            entry.legacy_name = row.legacy_name.clone();
        }
        entry.request_count = entry.request_count.saturating_add(row.request_count);
        entry.total_tokens = entry.total_tokens.saturating_add(row.total_tokens);
        entry.total_cost_usd += row.total_cost_usd;
    }
}

fn finalize_usage_leaderboard_rows(
    grouped: BTreeMap<String, StoredUsageLeaderboardSummary>,
) -> Vec<StoredUsageLeaderboardSummary> {
    grouped.into_values().collect()
}

async fn fetch_usage_leaderboard_query<'q>(
    query: Query<'q, Postgres, PgArguments>,
    pool: &PgPool,
) -> Result<Vec<StoredUsageLeaderboardSummary>, DataLayerError> {
    let mut rows = query.fetch(pool);
    let mut items = Vec::new();
    while let Some(row) = rows.try_next().await.map_postgres_err()? {
        items.push(decode_usage_leaderboard_row(&row)?);
    }
    Ok(items)
}

pub(in crate::usage) struct UsageLeaderboardSqlFragments {
    pub(in crate::usage) filtered_extra_where: &'static str,
    pub(in crate::usage) group_key_expr: &'static str,
    pub(in crate::usage) legacy_name_expr: &'static str,
}

fn usage_leaderboard_sql_fragments(
    group_by: UsageLeaderboardGroupBy,
) -> UsageLeaderboardSqlFragments {
    match group_by {
        UsageLeaderboardGroupBy::Model => UsageLeaderboardSqlFragments {
            filtered_extra_where: "",
            group_key_expr: "\"usage\".model",
            legacy_name_expr: "NULL::varchar",
        },
        UsageLeaderboardGroupBy::User => UsageLeaderboardSqlFragments {
            filtered_extra_where: " AND \"usage\".user_id IS NOT NULL",
            group_key_expr: "\"usage\".user_id",
            legacy_name_expr: "NULLIF(BTRIM(\"usage\".username), '')",
        },
        UsageLeaderboardGroupBy::ApiKey => UsageLeaderboardSqlFragments {
            filtered_extra_where: " AND \"usage\".api_key_id IS NOT NULL",
            group_key_expr: "\"usage\".api_key_id",
            legacy_name_expr: "NULLIF(BTRIM(\"usage\".api_key_name), '')",
        },
    }
}

impl SqlxUsageReadRepository {
    pub(in crate::usage) async fn summarize_usage_leaderboard_raw(
        &self,
        query: &UsageLeaderboardQuery,
    ) -> Result<Vec<StoredUsageLeaderboardSummary>, DataLayerError> {
        let fragments = usage_leaderboard_sql_fragments(query.group_by);
        let sql = format!(
            r#"
SELECT
  {group_key_expr} AS group_key,
  MAX({legacy_name_expr}) AS legacy_name,
  COUNT(*)::BIGINT AS request_count,
  COALESCE(SUM(GREATEST(COALESCE("usage".total_tokens, 0), 0)), 0)::BIGINT AS total_tokens,
  COALESCE(SUM(COALESCE(CAST("usage".total_cost_usd AS DOUBLE PRECISION), 0)), 0)
    AS total_cost_usd
FROM usage_billing_facts AS "usage"
WHERE "usage".created_at >= TO_TIMESTAMP($1::double precision)
  AND "usage".created_at < TO_TIMESTAMP($2::double precision)
  AND "usage".status NOT IN ('pending', 'streaming')
  AND "usage".provider_name NOT IN ('unknown', 'pending')
  {filtered_extra_where}
  AND ($3::varchar IS NULL OR "usage".user_id = $3)
  AND ($4::varchar IS NULL OR "usage".provider_name = $4)
  AND ($5::varchar IS NULL OR "usage".model = $5)
  AND ($6::text[] IS NULL OR "usage".user_id::text = ANY($6))
  AND ($7::text[] IS NULL OR "usage".provider_name = ANY($7))
GROUP BY group_key
ORDER BY group_key ASC
"#,
            group_key_expr = fragments.group_key_expr,
            legacy_name_expr = fragments.legacy_name_expr,
            filtered_extra_where = fragments.filtered_extra_where,
        );
        let mut rows = sqlx::query(&sql)
            .bind(query.created_from_unix_secs as f64)
            .bind(query.created_until_unix_secs as f64)
            .bind(query.user_id.as_deref())
            .bind(query.provider_name.as_deref())
            .bind(query.model.as_deref())
            .bind(query.user_ids.clone())
            .bind(query.provider_names.clone())
            .fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(decode_usage_leaderboard_row(&row)?);
        }
        Ok(items)
    }

    pub(in crate::usage) async fn summarize_usage_leaderboard_from_daily_aggregates(
        &self,
        start_day_utc: DateTime<Utc>,
        end_day_utc: DateTime<Utc>,
        query: &UsageLeaderboardQuery,
    ) -> Result<Option<Vec<StoredUsageLeaderboardSummary>>, DataLayerError> {
        if let Some(names) = query.provider_names.as_ref() {
            let group_key = match query.group_by {
                UsageLeaderboardGroupBy::User => "user_id",
                UsageLeaderboardGroupBy::Model => "model",
                UsageLeaderboardGroupBy::ApiKey => return Ok(None),
            };
            let mut builder = QueryBuilder::<Postgres>::new(format!(
                r#"
SELECT
  {group_key} AS group_key,
  MAX(NULLIF(BTRIM(username), '')) AS legacy_name,
  COALESCE(SUM(total_requests), 0)::BIGINT AS request_count,
  COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens,
  COALESCE(SUM(total_cost), 0)::DOUBLE PRECISION AS total_cost_usd
FROM stats_user_daily_model_provider
WHERE date >=
"#
            ));
            builder
                .push_bind(start_day_utc)
                .push(" AND date < ")
                .push_bind(end_day_utc);
            builder
                .push(" AND provider_name = ANY(")
                .push_bind(names.clone())
                .push("::text[])");
            push_usage_user_scope(
                &mut builder,
                "user_id",
                query.user_id.as_deref(),
                query.user_ids.as_deref(),
            );
            if let Some(provider) = query.provider_name.as_ref() {
                builder
                    .push(" AND provider_name = ")
                    .push_bind(provider.clone());
            }
            if let Some(model) = query.model.as_ref() {
                builder.push(" AND model = ").push_bind(model.clone());
            }
            builder.push(format!(" GROUP BY {group_key} ORDER BY {group_key}"));
            return fetch_usage_leaderboard_query(builder.build(), &self.pool)
                .await
                .map(Some);
        }
        let items = match query.group_by {
            UsageLeaderboardGroupBy::Model => {
                let mut builder = if let Some(user_id) = query.user_id.as_deref() {
                    if let Some(provider_name) = query.provider_name.as_deref() {
                        let mut builder = QueryBuilder::<Postgres>::new(
                            r#"
SELECT
  model AS group_key,
  NULL::varchar AS legacy_name,
  COALESCE(SUM(total_requests), 0)::BIGINT AS request_count,
  COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens,
  CAST(COALESCE(SUM(total_cost), 0) AS DOUBLE PRECISION) AS total_cost_usd
FROM stats_user_daily_model_provider
WHERE date >=
"#,
                        );
                        builder
                            .push_bind(start_day_utc)
                            .push(" AND date < ")
                            .push_bind(end_day_utc)
                            .push(" AND user_id = ")
                            .push_bind(user_id.to_string())
                            .push(" AND provider_name = ")
                            .push_bind(provider_name.to_string());
                        if let Some(model) = query.model.as_deref() {
                            builder.push(" AND model = ").push_bind(model.to_string());
                        }
                        builder.push(" GROUP BY model ORDER BY model ASC");
                        builder
                    } else {
                        let mut builder = QueryBuilder::<Postgres>::new(
                            r#"
SELECT
  model AS group_key,
  NULL::varchar AS legacy_name,
  COALESCE(SUM(total_requests), 0)::BIGINT AS request_count,
  COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens,
  CAST(COALESCE(SUM(total_cost), 0) AS DOUBLE PRECISION) AS total_cost_usd
FROM stats_user_daily_model
WHERE date >=
"#,
                        );
                        builder
                            .push_bind(start_day_utc)
                            .push(" AND date < ")
                            .push_bind(end_day_utc)
                            .push(" AND user_id = ")
                            .push_bind(user_id.to_string());
                        if let Some(model) = query.model.as_deref() {
                            builder.push(" AND model = ").push_bind(model.to_string());
                        }
                        builder.push(" GROUP BY model ORDER BY model ASC");
                        builder
                    }
                } else if let Some(provider_name) = query.provider_name.as_deref() {
                    let mut builder = QueryBuilder::<Postgres>::new(
                        r#"
SELECT
  model AS group_key,
  NULL::varchar AS legacy_name,
  COALESCE(SUM(total_requests), 0)::BIGINT AS request_count,
  COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens,
  CAST(COALESCE(SUM(total_cost), 0) AS DOUBLE PRECISION) AS total_cost_usd
FROM stats_daily_model_provider
WHERE date >=
"#,
                    );
                    builder
                        .push_bind(start_day_utc)
                        .push(" AND date < ")
                        .push_bind(end_day_utc)
                        .push(" AND provider_name = ")
                        .push_bind(provider_name.to_string());
                    if let Some(model) = query.model.as_deref() {
                        builder.push(" AND model = ").push_bind(model.to_string());
                    }
                    builder.push(" GROUP BY model ORDER BY model ASC");
                    builder
                } else {
                    let mut builder = QueryBuilder::<Postgres>::new(
                        r#"
SELECT
  model AS group_key,
  NULL::varchar AS legacy_name,
  COALESCE(SUM(total_requests), 0)::BIGINT AS request_count,
  COALESCE(
    SUM(input_tokens + output_tokens + cache_creation_tokens + cache_read_tokens),
    0
  )::BIGINT AS total_tokens,
  CAST(COALESCE(SUM(total_cost), 0) AS DOUBLE PRECISION) AS total_cost_usd
FROM stats_daily_model
WHERE date >=
"#,
                    );
                    builder
                        .push_bind(start_day_utc)
                        .push(" AND date < ")
                        .push_bind(end_day_utc);
                    if let Some(model) = query.model.as_deref() {
                        builder.push(" AND model = ").push_bind(model.to_string());
                    }
                    builder.push(" GROUP BY model ORDER BY model ASC");
                    builder
                };
                fetch_usage_leaderboard_query(builder.build(), &self.pool).await?
            }
            UsageLeaderboardGroupBy::User => {
                if query.provider_name.is_some() && query.model.is_some() {
                    return Ok(None);
                }
                let mut builder = if let Some(provider_name) = query.provider_name.as_deref() {
                    let mut builder = QueryBuilder::<Postgres>::new(
                        r#"
SELECT
  user_id AS group_key,
  MAX(NULLIF(BTRIM(username), '')) AS legacy_name,
  COALESCE(SUM(total_requests), 0)::BIGINT AS request_count,
  COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens,
  CAST(COALESCE(SUM(total_cost), 0) AS DOUBLE PRECISION) AS total_cost_usd
FROM stats_user_daily_provider
WHERE date >=
"#,
                    );
                    builder
                        .push_bind(start_day_utc)
                        .push(" AND date < ")
                        .push_bind(end_day_utc)
                        .push(" AND provider_name = ")
                        .push_bind(provider_name.to_string());
                    push_usage_user_scope(
                        &mut builder,
                        "user_id",
                        query.user_id.as_deref(),
                        query.user_ids.as_deref(),
                    );
                    builder.push(" GROUP BY user_id ORDER BY user_id ASC");
                    builder
                } else if let Some(model) = query.model.as_deref() {
                    let mut builder = QueryBuilder::<Postgres>::new(
                        r#"
SELECT
  user_id AS group_key,
  MAX(NULLIF(BTRIM(username), '')) AS legacy_name,
  COALESCE(SUM(total_requests), 0)::BIGINT AS request_count,
  COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens,
  CAST(COALESCE(SUM(total_cost), 0) AS DOUBLE PRECISION) AS total_cost_usd
FROM stats_user_daily_model
WHERE date >=
"#,
                    );
                    builder
                        .push_bind(start_day_utc)
                        .push(" AND date < ")
                        .push_bind(end_day_utc)
                        .push(" AND model = ")
                        .push_bind(model.to_string());
                    push_usage_user_scope(
                        &mut builder,
                        "user_id",
                        query.user_id.as_deref(),
                        query.user_ids.as_deref(),
                    );
                    builder.push(" GROUP BY user_id ORDER BY user_id ASC");
                    builder
                } else {
                    let mut builder = QueryBuilder::<Postgres>::new(
                        r#"
SELECT
  user_id AS group_key,
  MAX(NULLIF(BTRIM(username), '')) AS legacy_name,
  COALESCE(SUM(total_requests), 0)::BIGINT AS request_count,
  COALESCE(
    SUM(effective_input_tokens + output_tokens + cache_creation_tokens + cache_read_tokens),
    0
  )::BIGINT AS total_tokens,
  CAST(COALESCE(SUM(total_cost), 0) AS DOUBLE PRECISION) AS total_cost_usd
FROM stats_user_daily
WHERE date >=
"#,
                    );
                    builder
                        .push_bind(start_day_utc)
                        .push(" AND date < ")
                        .push_bind(end_day_utc)
                        .push(" AND user_id IS NOT NULL");
                    push_usage_user_scope(
                        &mut builder,
                        "user_id",
                        query.user_id.as_deref(),
                        query.user_ids.as_deref(),
                    );
                    builder.push(" GROUP BY user_id ORDER BY user_id ASC");
                    builder
                };
                fetch_usage_leaderboard_query(builder.build(), &self.pool).await?
            }
            UsageLeaderboardGroupBy::ApiKey => {
                if query.provider_name.is_some() || query.model.is_some() {
                    return Ok(None);
                }
                let mut builder = QueryBuilder::<Postgres>::new(
                    r#"
SELECT
  stats_daily_api_key.api_key_id AS group_key,
  COALESCE(
    MAX(NULLIF(BTRIM(stats_daily_api_key.api_key_name), '')),
    MAX(NULLIF(BTRIM(api_keys.name), ''))
  ) AS legacy_name,
  COALESCE(SUM(stats_daily_api_key.total_requests), 0)::BIGINT AS request_count,
  COALESCE(
    SUM(
      stats_daily_api_key.input_tokens
      + stats_daily_api_key.output_tokens
      + stats_daily_api_key.cache_creation_tokens
      + stats_daily_api_key.cache_read_tokens
    ),
    0
  )::BIGINT AS total_tokens,
  CAST(COALESCE(SUM(stats_daily_api_key.total_cost), 0) AS DOUBLE PRECISION) AS total_cost_usd
FROM stats_daily_api_key
LEFT JOIN api_keys ON api_keys.id = stats_daily_api_key.api_key_id
WHERE stats_daily_api_key.date >=
"#,
                );
                builder
                    .push_bind(start_day_utc)
                    .push(" AND stats_daily_api_key.date < ")
                    .push_bind(end_day_utc)
                    .push(" AND stats_daily_api_key.api_key_id IS NOT NULL");
                if let Some(user_id) = query.user_id.as_deref() {
                    builder
                        .push(" AND (api_keys.user_id = ")
                        .push_bind(user_id.to_string())
                        .push(
                            r#" OR (
  api_keys.id IS NULL
  AND stats_daily_api_key.api_key_id IN (
    SELECT identity_usage.api_key_id
    FROM usage AS identity_usage
    WHERE identity_usage.user_id = "#,
                        )
                        .push_bind(user_id.to_string())
                        .push(
                            r#"
      AND identity_usage.api_key_id IS NOT NULL
    GROUP BY identity_usage.api_key_id"#,
                        )
                        .push(")))");
                }
                builder.push(
                    " GROUP BY stats_daily_api_key.api_key_id ORDER BY stats_daily_api_key.api_key_id ASC",
                );
                fetch_usage_leaderboard_query(builder.build(), &self.pool).await?
            }
        };
        Ok(Some(items))
    }

    pub async fn summarize_usage_leaderboard(
        &self,
        query: &UsageLeaderboardQuery,
    ) -> Result<Vec<StoredUsageLeaderboardSummary>, DataLayerError> {
        let Some(cutoff_utc) = self.read_stats_daily_cutoff_date().await? else {
            return self.summarize_usage_leaderboard_raw(query).await;
        };

        let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
        let end_utc = dashboard_unix_secs_to_utc(query.created_until_unix_secs);
        let split = split_dashboard_daily_aggregate_range(start_utc, end_utc, cutoff_utc);
        let mut grouped = BTreeMap::new();

        if let Some((raw_start, raw_end)) = split.raw_leading {
            absorb_usage_leaderboard_rows(
                &mut grouped,
                self.summarize_usage_leaderboard_raw(&UsageLeaderboardQuery {
                    provider_names: query.provider_names.clone(),
                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                    ..query.clone()
                })
                .await?,
            );
        }

        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            if let Some(rows) = self
                .summarize_usage_leaderboard_from_daily_aggregates(
                    aggregate_start,
                    aggregate_end,
                    query,
                )
                .await?
            {
                absorb_usage_leaderboard_rows(&mut grouped, rows);
            } else {
                absorb_usage_leaderboard_rows(
                    &mut grouped,
                    self.summarize_usage_leaderboard_raw(&UsageLeaderboardQuery {
                        provider_names: query.provider_names.clone(),
                        created_from_unix_secs: dashboard_utc_to_unix_secs(aggregate_start),
                        created_until_unix_secs: dashboard_utc_to_unix_secs(aggregate_end),
                        ..query.clone()
                    })
                    .await?,
                );
            }
        }

        if let Some((raw_start, raw_end)) = split.raw_trailing {
            absorb_usage_leaderboard_rows(
                &mut grouped,
                self.summarize_usage_leaderboard_raw(&UsageLeaderboardQuery {
                    provider_names: query.provider_names.clone(),
                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                    ..query.clone()
                })
                .await?,
            );
        }

        Ok(finalize_usage_leaderboard_rows(grouped))
    }
}
