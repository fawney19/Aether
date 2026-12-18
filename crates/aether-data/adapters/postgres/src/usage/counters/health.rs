use super::queries::{
    READ_PENDING_USAGE_COUNTER_DELTAS_BY_KIND_SQL, READ_USAGE_COUNTER_HEALTH_SQL,
    READ_USAGE_COUNTER_PENDING_HEALTH_SQL, REBUILD_API_KEY_USAGE_STATS_SQL,
    REBUILD_PROVIDER_API_KEY_CODEX_WINDOW_USAGE_STATS_SQL,
    REBUILD_PROVIDER_API_KEY_USAGE_STATS_SQL, RESET_API_KEY_USAGE_STATS_SQL,
    RESET_PROVIDER_API_KEY_USAGE_STATS_SQL,
};
use crate::error::SqlxResultExt;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    UsageCounterHealthSnapshot, UsageCounterPendingHealthSnapshot,
};
use aether_data_contracts::DataLayerError;
use futures_util::future::BoxFuture;
use sqlx::Row;
use std::collections::BTreeMap;

impl SqlxUsageReadRepository {
    pub async fn read_usage_counter_health(
        &self,
    ) -> Result<UsageCounterHealthSnapshot, DataLayerError> {
        let row = sqlx::query(READ_USAGE_COUNTER_HEALTH_SQL)
            .fetch_one(&self.pool)
            .await
            .map_postgres_err()?;
        let mut snapshot = UsageCounterHealthSnapshot {
            pending_rows: row
                .try_get::<i64, _>("pending_rows")
                .map_postgres_err()?
                .max(0) as u64,
            processed_rows: row
                .try_get::<i64, _>("processed_rows")
                .map_postgres_err()?
                .max(0) as u64,
            oldest_pending_created_at_unix_secs: row
                .try_get::<Option<i64>, _>("oldest_pending_created_at_unix_secs")
                .map_postgres_err()?
                .map(|value| value.max(0) as u64),
            latest_processed_at_unix_secs: row
                .try_get::<Option<i64>, _>("latest_processed_at_unix_secs")
                .map_postgres_err()?
                .map(|value| value.max(0) as u64),
            pending_by_kind: BTreeMap::new(),
        };

        let pending_by_kind_rows = sqlx::query(READ_PENDING_USAGE_COUNTER_DELTAS_BY_KIND_SQL)
            .fetch_all(&self.pool)
            .await
            .map_postgres_err()?;
        for row in pending_by_kind_rows {
            let kind = row.try_get::<String, _>("kind").map_postgres_err()?;
            let pending_rows = row
                .try_get::<i64, _>("pending_rows")
                .map_postgres_err()?
                .max(0) as u64;
            snapshot.pending_by_kind.insert(kind, pending_rows);
        }
        Ok(snapshot)
    }

    pub async fn read_usage_counter_pending_health(
        &self,
    ) -> Result<UsageCounterPendingHealthSnapshot, DataLayerError> {
        let rows = sqlx::query(READ_USAGE_COUNTER_PENDING_HEALTH_SQL)
            .fetch_all(&self.pool)
            .await
            .map_postgres_err()?;
        let mut snapshot = UsageCounterPendingHealthSnapshot::default();
        for row in rows {
            let kind = row.try_get::<String, _>("kind").map_postgres_err()?;
            let pending_rows = row
                .try_get::<i64, _>("pending_rows")
                .map_postgres_err()?
                .max(0) as u64;
            let oldest_pending_created_at_unix_secs = row
                .try_get::<Option<i64>, _>("oldest_pending_created_at_unix_secs")
                .map_postgres_err()?
                .map(|value| value.max(0) as u64);

            snapshot.pending_rows = snapshot.pending_rows.saturating_add(pending_rows);
            if let Some(oldest) = oldest_pending_created_at_unix_secs {
                snapshot.oldest_pending_created_at_unix_secs = Some(
                    snapshot
                        .oldest_pending_created_at_unix_secs
                        .map_or(oldest, |current| current.min(oldest)),
                );
            }
            snapshot.pending_by_kind.insert(kind, pending_rows);
        }
        Ok(snapshot)
    }

    pub async fn rebuild_api_key_usage_stats(&self) -> Result<u64, DataLayerError> {
        self.tx_runner
            .run(crate::PostgresTransactionOptions::maintenance(), |tx| {
                Box::pin(async move {
                    sqlx::query(RESET_API_KEY_USAGE_STATS_SQL)
                        .execute(&mut **tx)
                        .await
                        .map_postgres_err()?;
                    let rows_affected = sqlx::query(REBUILD_API_KEY_USAGE_STATS_SQL)
                        .execute(&mut **tx)
                        .await
                        .map_postgres_err()?
                        .rows_affected();
                    Ok(rows_affected)
                }) as BoxFuture<'_, Result<u64, DataLayerError>>
            })
            .await
    }

    pub async fn rebuild_provider_api_key_usage_stats(&self) -> Result<u64, DataLayerError> {
        self.tx_runner
            .run(crate::PostgresTransactionOptions::maintenance(), |tx| {
                Box::pin(async move {
                    sqlx::query(RESET_PROVIDER_API_KEY_USAGE_STATS_SQL)
                        .execute(&mut **tx)
                        .await
                        .map_postgres_err()?;
                    let rows_affected = sqlx::query(REBUILD_PROVIDER_API_KEY_USAGE_STATS_SQL)
                        .execute(&mut **tx)
                        .await
                        .map_postgres_err()?
                        .rows_affected();
                    sqlx::query(REBUILD_PROVIDER_API_KEY_CODEX_WINDOW_USAGE_STATS_SQL)
                        .execute(&mut **tx)
                        .await
                        .map_postgres_err()?;
                    Ok(rows_affected)
                }) as BoxFuture<'_, Result<u64, DataLayerError>>
            })
            .await
    }
}
