use crate::error::SqlxResultExt;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    ProviderApiKeyWindowUsageRequest, StoredProviderApiKeyUsageSummary,
    StoredProviderApiKeyWindowUsageSummary, StoredProviderUsageSummary, StoredUsageUserTotals,
};
use aether_data_contracts::DataLayerError;
use futures_util::TryStreamExt;
use sqlx::{Postgres, QueryBuilder, Row};

const SUMMARIZE_PROVIDER_USAGE_SINCE_SQL: &str =
    include_str!("../queries/summarize_provider_usage_since_sql.sql");

pub(in crate::usage) const SUMMARIZE_TOTAL_TOKENS_BY_API_KEY_IDS_SQL: &str =
    include_str!("../queries/summarize_total_tokens_by_api_key_ids_sql.sql");

pub(in crate::usage) const SUMMARIZE_USAGE_TOTALS_BY_USER_IDS_SQL: &str =
    include_str!("../queries/summarize_usage_totals_by_user_ids_sql.sql");

pub(in crate::usage) const SUMMARIZE_USAGE_BY_PROVIDER_API_KEY_IDS_SQL: &str =
    include_str!("../queries/summarize_usage_by_provider_api_key_ids_sql.sql");

const SUMMARIZE_PROVIDER_API_KEY_WINDOW_USAGE_SQL: &str =
    include_str!("../queries/summarize_provider_api_key_window_usage_sql.sql");

impl SqlxUsageReadRepository {
    pub async fn summarize_provider_usage_since(
        &self,
        provider_id: &str,
        since_unix_secs: u64,
    ) -> Result<StoredProviderUsageSummary, DataLayerError> {
        let row = sqlx::query(SUMMARIZE_PROVIDER_USAGE_SINCE_SQL)
            .bind(provider_id)
            .bind(since_unix_secs as f64)
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?;

        Ok(StoredProviderUsageSummary {
            total_requests: row
                .try_get::<i64, _>("total_requests")
                .map_postgres_err()?
                .max(0) as u64,
            successful_requests: row
                .try_get::<i64, _>("successful_requests")
                .map_postgres_err()?
                .max(0) as u64,
            failed_requests: row
                .try_get::<i64, _>("failed_requests")
                .map_postgres_err()?
                .max(0) as u64,
            avg_response_time_ms: row
                .try_get::<f64, _>("avg_response_time_ms")
                .map_postgres_err()?,
            total_cost_usd: row.try_get::<f64, _>("total_cost_usd").map_postgres_err()?,
        })
    }

    pub async fn summarize_total_tokens_by_api_key_ids(
        &self,
        api_key_ids: &[String],
    ) -> Result<std::collections::BTreeMap<String, u64>, DataLayerError> {
        if api_key_ids.is_empty() {
            return Ok(std::collections::BTreeMap::new());
        }

        let mut totals = std::collections::BTreeMap::new();
        if let Some(cutoff_utc) = self.read_stats_daily_cutoff_date().await? {
            let mut aggregate_rows = sqlx::query(
                r#"
SELECT
  api_key_id,
  COALESCE(
    SUM(input_tokens + output_tokens + cache_creation_tokens + cache_read_tokens),
    0
  )::BIGINT AS total_tokens
FROM stats_daily_api_key
WHERE api_key_id = ANY($1::TEXT[])
  AND date < $2
GROUP BY api_key_id
ORDER BY api_key_id ASC
"#,
            )
            .bind(api_key_ids)
            .bind(cutoff_utc)
            .fetch(&self.pool);

            while let Some(row) = aggregate_rows.try_next().await.map_postgres_err()? {
                let api_key_id: String = row.try_get("api_key_id").map_postgres_err()?;
                let total_tokens = row
                    .try_get::<i64, _>("total_tokens")
                    .map_postgres_err()?
                    .max(0) as u64;
                totals.insert(api_key_id, total_tokens);
            }

            let mut builder = QueryBuilder::<Postgres>::new(
                r#"
SELECT
  api_key_id,
  COALESCE(
    SUM(GREATEST(COALESCE(total_tokens, 0), 0)),
    0
  )::BIGINT AS total_tokens
FROM usage_billing_facts AS "usage"
WHERE api_key_id = ANY(
"#,
            );
            builder
                .push_bind(api_key_ids)
                .push("::TEXT[]) AND created_at >= ")
                .push_bind(cutoff_utc)
                .push(
                    r#"
GROUP BY api_key_id
ORDER BY api_key_id ASC
"#,
                );

            let mut raw_rows = builder.build().fetch(&self.pool);
            while let Some(row) = raw_rows.try_next().await.map_postgres_err()? {
                let api_key_id: String = row.try_get("api_key_id").map_postgres_err()?;
                let total_tokens = row
                    .try_get::<i64, _>("total_tokens")
                    .map_postgres_err()?
                    .max(0) as u64;
                let entry = totals.entry(api_key_id).or_default();
                *entry = entry.saturating_add(total_tokens);
            }
            return Ok(totals);
        }

        let mut rows = sqlx::query(SUMMARIZE_TOTAL_TOKENS_BY_API_KEY_IDS_SQL)
            .bind(api_key_ids)
            .fetch(&self.pool);
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            let api_key_id: String = row.try_get("api_key_id").map_postgres_err()?;
            let total_tokens = row
                .try_get::<i64, _>("total_tokens")
                .map_postgres_err()?
                .max(0) as u64;
            totals.insert(api_key_id, total_tokens);
        }
        Ok(totals)
    }

    pub async fn summarize_usage_totals_by_user_ids(
        &self,
        user_ids: &[String],
    ) -> Result<Vec<StoredUsageUserTotals>, DataLayerError> {
        if user_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut totals = std::collections::BTreeMap::<String, StoredUsageUserTotals>::new();
        if let Some(cutoff_utc) = self.read_stats_daily_cutoff_date().await? {
            let mut summary_user_ids = std::collections::BTreeSet::<String>::new();
            let mut aggregate_rows = sqlx::query(
                r#"
SELECT
  user_id,
  COALESCE(all_time_requests, 0)::BIGINT AS request_count,
  COALESCE(
    all_time_input_tokens
      + all_time_output_tokens
      + all_time_cache_creation_tokens
      + all_time_cache_read_tokens,
    0
  )::BIGINT AS total_tokens
FROM stats_user_summary
WHERE user_id = ANY($1::TEXT[])
ORDER BY user_id ASC
"#,
            )
            .bind(user_ids)
            .fetch(&self.pool);

            while let Some(row) = aggregate_rows.try_next().await.map_postgres_err()? {
                let user_id = row.try_get::<String, _>("user_id").map_postgres_err()?;
                let request_count = row
                    .try_get::<i64, _>("request_count")
                    .map_postgres_err()?
                    .max(0) as u64;
                let total_tokens = row
                    .try_get::<i64, _>("total_tokens")
                    .map_postgres_err()?
                    .max(0) as u64;
                summary_user_ids.insert(user_id.clone());
                totals.insert(
                    user_id.clone(),
                    StoredUsageUserTotals {
                        user_id,
                        request_count,
                        total_tokens,
                    },
                );
            }

            let mut daily_rows = sqlx::query(
                r#"
SELECT
  user_id,
  COALESCE(SUM(total_requests), 0)::BIGINT AS request_count,
  COALESCE(
    SUM(input_tokens + output_tokens + cache_creation_tokens + cache_read_tokens),
    0
  )::BIGINT AS total_tokens
FROM stats_user_daily
WHERE user_id = ANY($1::TEXT[])
  AND date < $2
GROUP BY user_id
ORDER BY user_id ASC
"#,
            )
            .bind(user_ids)
            .bind(cutoff_utc)
            .fetch(&self.pool);

            while let Some(row) = daily_rows.try_next().await.map_postgres_err()? {
                let user_id = row.try_get::<String, _>("user_id").map_postgres_err()?;
                if summary_user_ids.contains(&user_id) {
                    continue;
                }
                let request_count = row
                    .try_get::<i64, _>("request_count")
                    .map_postgres_err()?
                    .max(0) as u64;
                let total_tokens = row
                    .try_get::<i64, _>("total_tokens")
                    .map_postgres_err()?
                    .max(0) as u64;
                totals.insert(
                    user_id.clone(),
                    StoredUsageUserTotals {
                        user_id,
                        request_count,
                        total_tokens,
                    },
                );
            }

            let mut builder = QueryBuilder::<Postgres>::new(
                r#"
SELECT
  "usage".user_id,
  COUNT(*)::BIGINT AS request_count,
  COALESCE(SUM(GREATEST(COALESCE("usage".total_tokens, 0), 0)), 0)::BIGINT AS total_tokens
FROM usage_billing_facts AS "usage"
WHERE "usage".user_id = ANY(
"#,
            );
            builder
                .push_bind(user_ids)
                .push("::TEXT[])")
                .push(" AND \"usage\".created_at >= ")
                .push_bind(cutoff_utc)
                .push(
                    r#"
  AND "usage".status NOT IN ('pending', 'streaming')
  AND "usage".provider_name NOT IN ('unknown', 'pending')
GROUP BY "usage".user_id
ORDER BY "usage".user_id ASC
"#,
                );

            let mut raw_rows = builder.build().fetch(&self.pool);
            while let Some(row) = raw_rows.try_next().await.map_postgres_err()? {
                let user_id = row.try_get::<String, _>("user_id").map_postgres_err()?;
                let request_count = row
                    .try_get::<i64, _>("request_count")
                    .map_postgres_err()?
                    .max(0) as u64;
                let total_tokens = row
                    .try_get::<i64, _>("total_tokens")
                    .map_postgres_err()?
                    .max(0) as u64;
                let entry =
                    totals
                        .entry(user_id.clone())
                        .or_insert_with(|| StoredUsageUserTotals {
                            user_id,
                            request_count: 0,
                            total_tokens: 0,
                        });
                entry.request_count = entry.request_count.saturating_add(request_count);
                entry.total_tokens = entry.total_tokens.saturating_add(total_tokens);
            }

            return Ok(totals.into_values().collect());
        }

        let mut rows = sqlx::query(SUMMARIZE_USAGE_TOTALS_BY_USER_IDS_SQL)
            .bind(user_ids)
            .fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            items.push(StoredUsageUserTotals {
                user_id: row.try_get::<String, _>("user_id").map_postgres_err()?,
                request_count: row
                    .try_get::<i64, _>("request_count")
                    .map_postgres_err()?
                    .max(0) as u64,
                total_tokens: row
                    .try_get::<i64, _>("total_tokens")
                    .map_postgres_err()?
                    .max(0) as u64,
            });
        }
        Ok(items)
    }

    pub async fn summarize_usage_by_provider_api_key_ids(
        &self,
        provider_api_key_ids: &[String],
    ) -> Result<std::collections::BTreeMap<String, StoredProviderApiKeyUsageSummary>, DataLayerError>
    {
        if provider_api_key_ids.is_empty() {
            return Ok(std::collections::BTreeMap::new());
        }

        let mut rows = sqlx::query(SUMMARIZE_USAGE_BY_PROVIDER_API_KEY_IDS_SQL)
            .bind(provider_api_key_ids)
            .fetch(&self.pool);

        let mut summaries = std::collections::BTreeMap::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            let provider_api_key_id: String =
                row.try_get("provider_api_key_id").map_postgres_err()?;
            let request_count = row
                .try_get::<i64, _>("request_count")
                .map_postgres_err()?
                .try_into()
                .map_err(|_| {
                    DataLayerError::UnexpectedValue(
                        "usage.request_count aggregate is negative".to_string(),
                    )
                })?;
            let total_tokens = row
                .try_get::<i64, _>("total_tokens")
                .map_postgres_err()?
                .try_into()
                .map_err(|_| {
                    DataLayerError::UnexpectedValue(
                        "usage.total_tokens aggregate is negative".to_string(),
                    )
                })?;
            let total_cost_usd: f64 = row.try_get("total_cost_usd").map_postgres_err()?;
            if !total_cost_usd.is_finite() {
                return Err(DataLayerError::UnexpectedValue(
                    "usage.total_cost_usd aggregate is not finite".to_string(),
                ));
            }
            let last_used_at_unix_secs = row
                .try_get::<Option<i64>, _>("last_used_at_unix_secs")
                .map_postgres_err()?
                .map(|value| {
                    value.try_into().map_err(|_| {
                        DataLayerError::UnexpectedValue(
                            "usage.last_used_at_unix_secs aggregate is negative".to_string(),
                        )
                    })
                })
                .transpose()?;

            summaries.insert(
                provider_api_key_id.clone(),
                StoredProviderApiKeyUsageSummary {
                    provider_api_key_id,
                    request_count,
                    total_tokens,
                    total_cost_usd,
                    last_used_at_unix_secs,
                },
            );
        }

        Ok(summaries)
    }

    pub async fn summarize_usage_by_provider_api_key_windows(
        &self,
        requests: &[ProviderApiKeyWindowUsageRequest],
    ) -> Result<Vec<StoredProviderApiKeyWindowUsageSummary>, DataLayerError> {
        if requests.is_empty() {
            return Ok(Vec::new());
        }

        let mut provider_api_key_ids = Vec::with_capacity(requests.len());
        let mut window_codes = Vec::with_capacity(requests.len());
        let mut start_unix_secs = Vec::with_capacity(requests.len());
        let mut end_unix_secs = Vec::with_capacity(requests.len());

        for request in requests {
            let provider_api_key_id = request.provider_api_key_id.trim();
            if provider_api_key_id.is_empty() {
                return Err(DataLayerError::InvalidInput(
                    "provider api key window usage provider_api_key_id cannot be empty".to_string(),
                ));
            }
            let window_code = request.window_code.trim();
            if window_code.is_empty() {
                return Err(DataLayerError::InvalidInput(
                    "provider api key window usage window_code cannot be empty".to_string(),
                ));
            }
            if request.start_unix_secs >= request.end_unix_secs {
                return Err(DataLayerError::InvalidInput(
                    "provider api key window usage range must be non-empty".to_string(),
                ));
            }

            provider_api_key_ids.push(provider_api_key_id.to_string());
            window_codes.push(window_code.to_string());
            start_unix_secs.push(i64::try_from(request.start_unix_secs).map_err(|_| {
                DataLayerError::InvalidInput(
                    "provider api key window usage start_unix_secs is out of range".to_string(),
                )
            })?);
            end_unix_secs.push(i64::try_from(request.end_unix_secs).map_err(|_| {
                DataLayerError::InvalidInput(
                    "provider api key window usage end_unix_secs is out of range".to_string(),
                )
            })?);
        }

        let mut rows = sqlx::query(SUMMARIZE_PROVIDER_API_KEY_WINDOW_USAGE_SQL)
            .bind(&provider_api_key_ids)
            .bind(&window_codes)
            .bind(&start_unix_secs)
            .bind(&end_unix_secs)
            .fetch(&self.pool);

        let mut summaries = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            let total_cost_usd = row.try_get::<f64, _>("total_cost_usd").map_postgres_err()?;
            if !total_cost_usd.is_finite() {
                return Err(DataLayerError::UnexpectedValue(
                    "usage.total_cost_usd window aggregate is not finite".to_string(),
                ));
            }

            summaries.push(StoredProviderApiKeyWindowUsageSummary {
                provider_api_key_id: row
                    .try_get::<String, _>("provider_api_key_id")
                    .map_postgres_err()?,
                window_code: row.try_get::<String, _>("window_code").map_postgres_err()?,
                request_count: row
                    .try_get::<i64, _>("request_count")
                    .map_postgres_err()?
                    .try_into()
                    .map_err(|_| {
                        DataLayerError::UnexpectedValue(
                            "usage.request_count window aggregate is negative".to_string(),
                        )
                    })?,
                total_tokens: row
                    .try_get::<i64, _>("total_tokens")
                    .map_postgres_err()?
                    .try_into()
                    .map_err(|_| {
                        DataLayerError::UnexpectedValue(
                            "usage.total_tokens window aggregate is negative".to_string(),
                        )
                    })?,
                total_cost_usd,
            });
        }

        Ok(summaries)
    }
}
