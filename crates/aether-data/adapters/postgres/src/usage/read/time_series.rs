use super::filters::push_usage_user_scope;
use super::windows::{
    dashboard_unix_secs_to_utc, dashboard_utc_to_unix_secs, split_dashboard_daily_aggregate_range,
    split_dashboard_hourly_aggregate_range,
};
use crate::error::SqlxResultExt;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    StoredUsageTimeSeriesBucket, UsageTimeSeriesGranularity, UsageTimeSeriesQuery,
};
use aether_data_contracts::DataLayerError;
use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use sqlx::postgres::PgRow;
use sqlx::{Postgres, QueryBuilder, Row};
use std::collections::BTreeMap;

fn decode_usage_time_series_bucket_row(
    row: &PgRow,
) -> Result<StoredUsageTimeSeriesBucket, DataLayerError> {
    Ok(StoredUsageTimeSeriesBucket {
        bucket_key: row.try_get::<String, _>("bucket_key").map_postgres_err()?,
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
        total_cost_usd: row.try_get::<f64, _>("total_cost_usd").map_postgres_err()?,
        total_response_time_ms: row
            .try_get::<f64, _>("total_response_time_ms")
            .map_postgres_err()?,
    })
}

fn absorb_usage_time_series_buckets(
    target: &mut BTreeMap<String, StoredUsageTimeSeriesBucket>,
    buckets: Vec<StoredUsageTimeSeriesBucket>,
) {
    for bucket in buckets {
        let entry = target.entry(bucket.bucket_key.clone()).or_insert_with(|| {
            StoredUsageTimeSeriesBucket {
                bucket_key: bucket.bucket_key.clone(),
                ..Default::default()
            }
        });
        entry.total_requests = entry.total_requests.saturating_add(bucket.total_requests);
        entry.input_tokens = entry.input_tokens.saturating_add(bucket.input_tokens);
        entry.output_tokens = entry.output_tokens.saturating_add(bucket.output_tokens);
        entry.cache_creation_tokens = entry
            .cache_creation_tokens
            .saturating_add(bucket.cache_creation_tokens);
        entry.cache_read_tokens = entry
            .cache_read_tokens
            .saturating_add(bucket.cache_read_tokens);
        entry.total_cost_usd += bucket.total_cost_usd;
        entry.total_response_time_ms += bucket.total_response_time_ms;
    }
}

fn finalize_usage_time_series_buckets(
    grouped: BTreeMap<String, StoredUsageTimeSeriesBucket>,
) -> Vec<StoredUsageTimeSeriesBucket> {
    grouped.into_values().collect()
}

impl SqlxUsageReadRepository {
    async fn summarize_usage_time_series_raw(
        &self,
        query: &UsageTimeSeriesQuery,
        excluded_only: bool,
    ) -> Result<Vec<StoredUsageTimeSeriesBucket>, DataLayerError> {
        let mut builder = QueryBuilder::<Postgres>::new("SELECT ");
        match query.granularity {
            UsageTimeSeriesGranularity::Day => {
                builder
                    .push("TO_CHAR(date_trunc('day', \"usage\".created_at + (")
                    .push_bind(query.tz_offset_minutes)
                    .push("::integer * INTERVAL '1 minute')), 'YYYY-MM-DD') AS bucket_key");
            }
            UsageTimeSeriesGranularity::Hour => {
                builder
                    .push("TO_CHAR(date_trunc('hour', \"usage\".created_at + (")
                    .push_bind(query.tz_offset_minutes)
                    .push("::integer * INTERVAL '1 minute')), 'YYYY-MM-DD\"T\"HH24:00:00+00:00') AS bucket_key");
            }
        }
        builder.push(
            r#",
  COUNT(*)::BIGINT AS total_requests,
  COALESCE(SUM(GREATEST(COALESCE("usage".input_tokens, 0), 0)), 0)::BIGINT AS input_tokens,
  COALESCE(SUM(GREATEST(COALESCE("usage".output_tokens, 0), 0)), 0)::BIGINT AS output_tokens,
  COALESCE(SUM(GREATEST(COALESCE("usage".cache_creation_input_tokens, 0), 0)), 0)::BIGINT
    AS cache_creation_tokens,
  COALESCE(SUM(GREATEST(COALESCE("usage".cache_read_input_tokens, 0), 0)), 0)::BIGINT
    AS cache_read_tokens,
  COALESCE(SUM(COALESCE(CAST("usage".total_cost_usd AS DOUBLE PRECISION), 0)), 0)
    AS total_cost_usd,
  COALESCE(SUM(GREATEST(COALESCE("usage".response_time_ms, 0), 0)::DOUBLE PRECISION), 0)
    AS total_response_time_ms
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
        push_usage_user_scope(
            &mut builder,
            "\"usage\".user_id",
            query.user_id.as_deref(),
            query.user_ids.as_deref(),
        );
        if let Some(names) = query.provider_names.as_ref() {
            builder
                .push(" AND \"usage\".provider_name = ANY(")
                .push_bind(names.clone())
                .push("::text[])");
        }
        if let Some(provider_name) = query.provider_name.as_deref() {
            builder.push(if has_where { " AND " } else { " WHERE " });
            has_where = true;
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
        if excluded_only {
            builder.push(if has_where { " AND " } else { " WHERE " });
            builder.push(
                r#"(
  "usage".status IS NULL
  OR "usage".status IN ('pending', 'streaming')
  OR "usage".provider_name IS NULL
  OR "usage".provider_name IN ('unknown', 'pending')
)"#,
            );
        }
        builder.push(" GROUP BY bucket_key ORDER BY bucket_key ASC");

        let mut rows = builder.build().fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(decode_usage_time_series_bucket_row(&row)?);
        }
        Ok(items)
    }

    pub(in crate::usage) async fn summarize_usage_time_series_from_daily_aggregates(
        &self,
        start_day_utc: DateTime<Utc>,
        end_day_utc: DateTime<Utc>,
        user_id: Option<&str>,
        user_ids: Option<&[String]>,
        provider_names: Option<&[String]>,
    ) -> Result<Vec<StoredUsageTimeSeriesBucket>, DataLayerError> {
        if start_day_utc >= end_day_utc {
            return Ok(Vec::new());
        }

        let scoped_to_users = user_id.is_some() || user_ids.is_some();
        let mut builder = QueryBuilder::<Postgres>::new(
            r#"
SELECT
  TO_CHAR(date, 'YYYY-MM-DD') AS bucket_key,
  COALESCE(SUM(total_requests), 0)::BIGINT AS total_requests,
  COALESCE(SUM(input_tokens), 0)::BIGINT AS input_tokens,
  COALESCE(SUM(output_tokens), 0)::BIGINT AS output_tokens,
  COALESCE(SUM(cache_creation_tokens), 0)::BIGINT AS cache_creation_tokens,
  COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  COALESCE(SUM(CAST(total_cost AS DOUBLE PRECISION)), 0) AS total_cost_usd,
  COALESCE(SUM(CAST(response_time_sum_ms AS DOUBLE PRECISION)), 0)
    AS total_response_time_ms
FROM "#,
        );
        builder.push(if provider_names.is_some() {
            "stats_user_daily_provider"
        } else if scoped_to_users {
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
        if let Some(names) = provider_names {
            builder
                .push(" AND provider_name = ANY(")
                .push_bind(names.to_vec())
                .push("::text[])");
        }
        builder.push(" GROUP BY date ORDER BY date ASC");

        let mut rows = builder.build().fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(decode_usage_time_series_bucket_row(&row)?);
        }
        Ok(items)
    }

    pub(in crate::usage) async fn summarize_usage_time_series_from_hourly_aggregates(
        &self,
        start_utc: DateTime<Utc>,
        end_utc: DateTime<Utc>,
        granularity: UsageTimeSeriesGranularity,
        tz_offset_minutes: i32,
    ) -> Result<Vec<StoredUsageTimeSeriesBucket>, DataLayerError> {
        if start_utc >= end_utc {
            return Ok(Vec::new());
        }

        let mut builder = QueryBuilder::<Postgres>::new("SELECT ");
        match granularity {
            UsageTimeSeriesGranularity::Day => {
                builder
                    .push("TO_CHAR(date_trunc('day', hour_utc + (")
                    .push_bind(tz_offset_minutes)
                    .push("::integer * INTERVAL '1 minute')), 'YYYY-MM-DD') AS bucket_key");
            }
            UsageTimeSeriesGranularity::Hour => {
                builder
                    .push("TO_CHAR(date_trunc('hour', hour_utc + (")
                    .push_bind(tz_offset_minutes)
                    .push("::integer * INTERVAL '1 minute')), 'YYYY-MM-DD\"T\"HH24:00:00+00:00') AS bucket_key");
            }
        }
        builder.push(
            r#",
  COALESCE(SUM(total_requests), 0)::BIGINT AS total_requests,
  COALESCE(SUM(input_tokens), 0)::BIGINT AS input_tokens,
  COALESCE(SUM(output_tokens), 0)::BIGINT AS output_tokens,
  COALESCE(SUM(cache_creation_tokens), 0)::BIGINT AS cache_creation_tokens,
  COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
  COALESCE(SUM(CAST(total_cost AS DOUBLE PRECISION)), 0) AS total_cost_usd,
  COALESCE(SUM(CAST(response_time_sum_ms AS DOUBLE PRECISION)), 0) AS total_response_time_ms
FROM stats_hourly
WHERE is_complete IS TRUE
  AND hour_utc >= "#,
        );
        builder.push_bind(start_utc).push(
            r#"
  AND hour_utc < "#,
        );
        builder
            .push_bind(end_utc)
            .push("\nGROUP BY bucket_key ORDER BY bucket_key ASC");

        let mut rows = builder.build().fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(decode_usage_time_series_bucket_row(&row)?);
        }
        Ok(items)
    }

    pub async fn summarize_usage_time_series(
        &self,
        query: &UsageTimeSeriesQuery,
    ) -> Result<Vec<StoredUsageTimeSeriesBucket>, DataLayerError> {
        if query.provider_name.is_some() || query.model.is_some() {
            return self.summarize_usage_time_series_raw(query, false).await;
        }

        if query.granularity == UsageTimeSeriesGranularity::Day && query.tz_offset_minutes == 0 {
            if let Some(cutoff_utc) = self.read_stats_daily_cutoff_date().await? {
                let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
                let end_utc = dashboard_unix_secs_to_utc(query.created_until_unix_secs);
                let split = split_dashboard_daily_aggregate_range(start_utc, end_utc, cutoff_utc);
                if let Some((aggregate_start, aggregate_end)) = split.aggregate {
                    let mut grouped = BTreeMap::<String, StoredUsageTimeSeriesBucket>::new();
                    if let Some((raw_start, raw_end)) = split.raw_leading {
                        absorb_usage_time_series_buckets(
                            &mut grouped,
                            self.summarize_usage_time_series_raw(
                                &UsageTimeSeriesQuery {
                                    provider_names: query.provider_names.clone(),
                                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                                    granularity: UsageTimeSeriesGranularity::Day,
                                    tz_offset_minutes: 0,
                                    user_id: query.user_id.clone(),
                                    user_ids: query.user_ids.clone(),
                                    provider_name: None,
                                    model: None,
                                },
                                false,
                            )
                            .await?,
                        );
                    }
                    absorb_usage_time_series_buckets(
                        &mut grouped,
                        self.summarize_usage_time_series_from_daily_aggregates(
                            aggregate_start,
                            aggregate_end,
                            query.user_id.as_deref(),
                            query.user_ids.as_deref(),
                            query.provider_names.as_deref(),
                        )
                        .await?,
                    );
                    absorb_usage_time_series_buckets(
                        &mut grouped,
                        self.summarize_usage_time_series_raw(
                            &UsageTimeSeriesQuery {
                                provider_names: query.provider_names.clone(),
                                created_from_unix_secs: dashboard_utc_to_unix_secs(aggregate_start),
                                created_until_unix_secs: dashboard_utc_to_unix_secs(aggregate_end),
                                granularity: UsageTimeSeriesGranularity::Day,
                                tz_offset_minutes: 0,
                                user_id: query.user_id.clone(),
                                user_ids: query.user_ids.clone(),
                                provider_name: None,
                                model: None,
                            },
                            true,
                        )
                        .await?,
                    );
                    if let Some((raw_start, raw_end)) = split.raw_trailing {
                        absorb_usage_time_series_buckets(
                            &mut grouped,
                            self.summarize_usage_time_series_raw(
                                &UsageTimeSeriesQuery {
                                    provider_names: query.provider_names.clone(),
                                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                                    granularity: UsageTimeSeriesGranularity::Day,
                                    tz_offset_minutes: 0,
                                    user_id: query.user_id.clone(),
                                    user_ids: query.user_ids.clone(),
                                    provider_name: None,
                                    model: None,
                                },
                                false,
                            )
                            .await?,
                        );
                    }
                    return Ok(finalize_usage_time_series_buckets(grouped));
                }
            }
        }

        if query.provider_names.is_none()
            && query.user_id.is_none()
            && query.user_ids.is_none()
            && query.tz_offset_minutes % 60 == 0
        {
            if let Some(cutoff_utc) = self.read_stats_hourly_cutoff().await? {
                let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
                let end_utc = dashboard_unix_secs_to_utc(query.created_until_unix_secs);
                let split = split_dashboard_hourly_aggregate_range(start_utc, end_utc, cutoff_utc);
                if let Some((aggregate_start, aggregate_end)) = split.aggregate {
                    let mut grouped = BTreeMap::<String, StoredUsageTimeSeriesBucket>::new();
                    if let Some((raw_start, raw_end)) = split.raw_leading {
                        absorb_usage_time_series_buckets(
                            &mut grouped,
                            self.summarize_usage_time_series_raw(
                                &UsageTimeSeriesQuery {
                                    provider_names: query.provider_names.clone(),
                                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                                    granularity: query.granularity,
                                    tz_offset_minutes: query.tz_offset_minutes,
                                    user_id: None,
                                    user_ids: None,
                                    provider_name: None,
                                    model: None,
                                },
                                false,
                            )
                            .await?,
                        );
                    }
                    absorb_usage_time_series_buckets(
                        &mut grouped,
                        self.summarize_usage_time_series_from_hourly_aggregates(
                            aggregate_start,
                            aggregate_end,
                            query.granularity,
                            query.tz_offset_minutes,
                        )
                        .await?,
                    );
                    absorb_usage_time_series_buckets(
                        &mut grouped,
                        self.summarize_usage_time_series_raw(
                            &UsageTimeSeriesQuery {
                                provider_names: query.provider_names.clone(),
                                created_from_unix_secs: dashboard_utc_to_unix_secs(aggregate_start),
                                created_until_unix_secs: dashboard_utc_to_unix_secs(aggregate_end),
                                granularity: query.granularity,
                                tz_offset_minutes: query.tz_offset_minutes,
                                user_id: None,
                                user_ids: None,
                                provider_name: None,
                                model: None,
                            },
                            true,
                        )
                        .await?,
                    );
                    if let Some((raw_start, raw_end)) = split.raw_trailing {
                        absorb_usage_time_series_buckets(
                            &mut grouped,
                            self.summarize_usage_time_series_raw(
                                &UsageTimeSeriesQuery {
                                    provider_names: query.provider_names.clone(),
                                    created_from_unix_secs: dashboard_utc_to_unix_secs(raw_start),
                                    created_until_unix_secs: dashboard_utc_to_unix_secs(raw_end),
                                    granularity: query.granularity,
                                    tz_offset_minutes: query.tz_offset_minutes,
                                    user_id: None,
                                    user_ids: None,
                                    provider_name: None,
                                    model: None,
                                },
                                false,
                            )
                            .await?,
                        );
                    }
                    return Ok(finalize_usage_time_series_buckets(grouped));
                }
            }
        }

        self.summarize_usage_time_series_raw(query, false).await
    }
}
