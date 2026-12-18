use super::windows::{dashboard_unix_secs_to_utc, split_dashboard_daily_aggregate_range};
use crate::error::SqlxResultExt;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{StoredUsageDailySummary, UsageDailyHeatmapQuery};
use aether_data_contracts::DataLayerError;
use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use sqlx::Row;

impl SqlxUsageReadRepository {
    pub(in crate::usage) async fn summarize_usage_daily_heatmap_raw_from_range(
        &self,
        start_utc: DateTime<Utc>,
        end_utc: DateTime<Utc>,
        user_id: Option<&str>,
    ) -> Result<Vec<StoredUsageDailySummary>, DataLayerError> {
        if start_utc >= end_utc {
            return Ok(Vec::new());
        }

        let mut sql = String::from(
            r#"SELECT
  DATE("usage".created_at) AS day,
  COUNT(*)::BIGINT AS requests,
  COALESCE(SUM(GREATEST(COALESCE("usage".total_tokens, 0), 0)), 0)::BIGINT AS total_tokens,
  COALESCE(SUM(CAST("usage".total_cost_usd AS DOUBLE PRECISION)), 0) AS total_cost_usd,
  COALESCE(SUM(CAST("usage".actual_total_cost_usd AS DOUBLE PRECISION)), 0) AS actual_total_cost_usd
FROM usage_billing_facts AS "usage"
WHERE "usage".created_at >= $1
  AND "usage".created_at < $2
  AND "usage".status NOT IN ('pending', 'streaming')
  AND "usage".provider_name NOT IN ('unknown', 'pending')"#,
        );
        let bind_index = 3;
        if user_id.is_some() {
            sql.push_str(&format!(" AND \"usage\".user_id = ${bind_index}"));
        }
        sql.push_str(" GROUP BY day ORDER BY day ASC");

        let mut q = sqlx::query(&sql).bind(start_utc).bind(end_utc);
        if let Some(user_id) = user_id {
            q = q.bind(user_id.to_string());
        }

        let mut rows = q.fetch(&self.pool);
        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            let day: chrono::NaiveDate = row.try_get("day").map_postgres_err()?;
            let requests: i64 = row.try_get("requests").map_postgres_err()?;
            let total_tokens: i64 = row.try_get("total_tokens").map_postgres_err()?;
            let total_cost_usd: f64 = row.try_get("total_cost_usd").map_postgres_err()?;
            let actual_total_cost_usd: f64 =
                row.try_get("actual_total_cost_usd").map_postgres_err()?;
            items.push(StoredUsageDailySummary {
                date: day.to_string(),
                requests: requests.max(0) as u64,
                total_tokens: total_tokens.max(0) as u64,
                total_cost_usd,
                actual_total_cost_usd,
            });
        }
        Ok(items)
    }

    pub(in crate::usage) async fn summarize_usage_daily_heatmap_from_daily_aggregates(
        &self,
        start_day_utc: DateTime<Utc>,
        end_day_utc: DateTime<Utc>,
        user_id: Option<&str>,
    ) -> Result<Vec<StoredUsageDailySummary>, DataLayerError> {
        if start_day_utc >= end_day_utc {
            return Ok(Vec::new());
        }

        let mut rows = if let Some(user_id) = user_id {
            sqlx::query(
                r#"
SELECT
  date,
  total_requests::BIGINT AS total_requests,
  input_tokens::BIGINT AS input_tokens,
  output_tokens::BIGINT AS output_tokens,
  cache_creation_tokens::BIGINT AS cache_creation_tokens,
  cache_read_tokens::BIGINT AS cache_read_tokens,
  total_cost::DOUBLE PRECISION AS total_cost,
  COALESCE(actual_total_cost, 0)::DOUBLE PRECISION AS actual_total_cost
FROM stats_user_daily
WHERE user_id = $1
  AND date >= $2
  AND date < $3
ORDER BY date ASC
"#,
            )
            .bind(user_id)
            .bind(start_day_utc)
            .bind(end_day_utc)
            .fetch(&self.pool)
        } else {
            sqlx::query(
                r#"
SELECT
  date,
  total_requests::BIGINT AS total_requests,
  input_tokens::BIGINT AS input_tokens,
  output_tokens::BIGINT AS output_tokens,
  cache_creation_tokens::BIGINT AS cache_creation_tokens,
  cache_read_tokens::BIGINT AS cache_read_tokens,
  total_cost::DOUBLE PRECISION AS total_cost,
  actual_total_cost::DOUBLE PRECISION AS actual_total_cost
FROM stats_daily
WHERE date >= $1
  AND date < $2
ORDER BY date ASC
"#,
            )
            .bind(start_day_utc)
            .bind(end_day_utc)
            .fetch(&self.pool)
        };

        let mut items = Vec::new();
        while let Some(row) = rows.try_next().await.map_postgres_err()? {
            let date = row.try_get::<DateTime<Utc>, _>("date").map_postgres_err()?;
            let requests = row.try_get::<i64, _>("total_requests").map_postgres_err()?;
            let input_tokens = row.try_get::<i64, _>("input_tokens").map_postgres_err()?;
            let output_tokens = row.try_get::<i64, _>("output_tokens").map_postgres_err()?;
            let cache_creation_tokens = row
                .try_get::<i64, _>("cache_creation_tokens")
                .map_postgres_err()?;
            let cache_read_tokens = row
                .try_get::<i64, _>("cache_read_tokens")
                .map_postgres_err()?;
            let total_cost_usd = row.try_get::<f64, _>("total_cost").map_postgres_err()?;
            let actual_total_cost_usd = row
                .try_get::<f64, _>("actual_total_cost")
                .map_postgres_err()?;
            items.push(StoredUsageDailySummary {
                date: date.date_naive().to_string(),
                requests: requests.max(0) as u64,
                total_tokens: input_tokens
                    .saturating_add(output_tokens)
                    .saturating_add(cache_creation_tokens)
                    .saturating_add(cache_read_tokens)
                    .max(0) as u64,
                total_cost_usd,
                actual_total_cost_usd,
            });
        }

        Ok(items)
    }

    pub async fn summarize_usage_daily_heatmap(
        &self,
        query: &UsageDailyHeatmapQuery,
    ) -> Result<Vec<StoredUsageDailySummary>, DataLayerError> {
        let start_utc = dashboard_unix_secs_to_utc(query.created_from_unix_secs);
        let end_utc = Utc::now() + chrono::Duration::seconds(1);
        let user_id = query.user_id.as_deref();

        let Some(cutoff_utc) = self.read_stats_daily_cutoff_date().await? else {
            return self
                .summarize_usage_daily_heatmap_raw_from_range(start_utc, end_utc, user_id)
                .await;
        };

        let split = split_dashboard_daily_aggregate_range(start_utc, end_utc, cutoff_utc);
        let Some(_) = split.aggregate else {
            return self
                .summarize_usage_daily_heatmap_raw_from_range(start_utc, end_utc, user_id)
                .await;
        };

        let mut items = Vec::new();
        if let Some((raw_start, raw_end)) = split.raw_leading {
            items.extend(
                self.summarize_usage_daily_heatmap_raw_from_range(raw_start, raw_end, user_id)
                    .await?,
            );
        }
        if let Some((aggregate_start, aggregate_end)) = split.aggregate {
            items.extend(
                self.summarize_usage_daily_heatmap_from_daily_aggregates(
                    aggregate_start,
                    aggregate_end,
                    user_id,
                )
                .await?,
            );
        }
        if let Some((raw_start, raw_end)) = split.raw_trailing {
            items.extend(
                self.summarize_usage_daily_heatmap_raw_from_range(raw_start, raw_end, user_id)
                    .await?,
            );
        }
        items.sort_by(|left, right| left.date.cmp(&right.date));
        Ok(items)
    }
}
