use super::aggregation::{UsageCounterDeltaAggregates, UsageCounterDeltaRow};
use super::queries::{
    APPLY_API_KEY_LAST_USED_DELTA_SQL, APPLY_API_KEY_USAGE_DELTA_SQL,
    APPLY_GLOBAL_MODEL_USAGE_DELTA_SQL, APPLY_MANAGEMENT_TOKEN_COUNTER_DELTA_SQL,
    APPLY_PROVIDER_API_KEY_USAGE_DELTA_SQL, APPLY_PROVIDER_MONTHLY_USAGE_DELTA_SQL,
    APPLY_PROXY_NODE_COUNTER_DELTA_SQL, CLAIM_USAGE_COUNTER_DELTAS_SQL,
    DELETE_PROCESSED_USAGE_COUNTER_DELTAS_SQL, MARK_USAGE_COUNTER_DELTAS_PROCESSED_SQL,
    TRY_LOCK_USAGE_COUNTER_FLUSH_SQL,
};
use crate::error::SqlxResultExt;
use crate::usage::mapping::numeric::optional_i64_to_unix_secs;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    ApiKeyLastUsedDelta, ApiKeyUsageDelta, ManagementTokenCounterDelta, ModelUsageDelta,
    ProviderApiKeyUsageDelta, ProxyNodeCounterDelta, UsageCounterFlushSummary,
};
use aether_data_contracts::DataLayerError;
use futures_util::future::BoxFuture;
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Postgres, Row};

async fn claim_usage_counter_deltas_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    batch_size: i64,
) -> Result<Vec<UsageCounterDeltaRow>, DataLayerError> {
    let rows = sqlx::query(CLAIM_USAGE_COUNTER_DELTAS_SQL)
        .bind(batch_size)
        .fetch_all(&mut **tx)
        .await
        .map_postgres_err()?;
    rows.iter().map(map_usage_counter_delta_row).collect()
}

async fn try_lock_usage_counter_flush_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
) -> Result<bool, DataLayerError> {
    sqlx::query_scalar::<_, bool>(TRY_LOCK_USAGE_COUNTER_FLUSH_SQL)
        .fetch_one(&mut **tx)
        .await
        .map_postgres_err()
}

fn map_usage_counter_delta_row(row: &PgRow) -> Result<UsageCounterDeltaRow, DataLayerError> {
    Ok(UsageCounterDeltaRow {
        id: row.try_get::<String, _>("id").map_postgres_err()?,
        kind: row.try_get::<String, _>("kind").map_postgres_err()?,
        target_id: row.try_get::<String, _>("target_id").map_postgres_err()?,
        target_tunnel_generation: row
            .try_get::<Option<String>, _>("target_tunnel_generation")
            .map_postgres_err()?,
        request_count_delta: row
            .try_get::<i64, _>("request_count_delta")
            .map_postgres_err()?,
        total_requests_delta: row
            .try_get::<i64, _>("total_requests_delta")
            .map_postgres_err()?,
        success_count_delta: row
            .try_get::<i64, _>("success_count_delta")
            .map_postgres_err()?,
        error_count_delta: row
            .try_get::<i64, _>("error_count_delta")
            .map_postgres_err()?,
        dns_failures_delta: row
            .try_get::<i64, _>("dns_failures_delta")
            .map_postgres_err()?,
        stream_errors_delta: row
            .try_get::<i64, _>("stream_errors_delta")
            .map_postgres_err()?,
        total_tokens_delta: row
            .try_get::<i64, _>("total_tokens_delta")
            .map_postgres_err()?,
        total_cost_usd_delta: row
            .try_get::<f64, _>("total_cost_usd_delta")
            .map_postgres_err()?,
        total_response_time_ms_delta: row
            .try_get::<i64, _>("total_response_time_ms_delta")
            .map_postgres_err()?,
        last_used_at_unix_secs: optional_i64_to_unix_secs(
            "usage_counter_deltas.last_used_at_unix_secs",
            row.try_get::<Option<i64>, _>("last_used_at_unix_secs")
                .map_postgres_err()?,
        )?,
        last_used_ip: row
            .try_get::<Option<String>, _>("last_used_ip")
            .map_postgres_err()?,
        candidate_last_used_at_unix_secs: optional_i64_to_unix_secs(
            "usage_counter_deltas.candidate_last_used_at_unix_secs",
            row.try_get::<Option<i64>, _>("candidate_last_used_at_unix_secs")
                .map_postgres_err()?,
        )?,
        removed_last_used_at_unix_secs: optional_i64_to_unix_secs(
            "usage_counter_deltas.removed_last_used_at_unix_secs",
            row.try_get::<Option<i64>, _>("removed_last_used_at_unix_secs")
                .map_postgres_err()?,
        )?,
        usage_created_at_unix_secs: optional_i64_to_unix_secs(
            "usage_counter_deltas.usage_created_at_unix_secs",
            row.try_get::<Option<i64>, _>("usage_created_at_unix_secs")
                .map_postgres_err()?,
        )?,
    })
}

async fn mark_usage_counter_deltas_processed_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    row_ids: &[String],
) -> Result<(), DataLayerError> {
    if row_ids.is_empty() {
        return Ok(());
    }
    sqlx::query(MARK_USAGE_COUNTER_DELTAS_PROCESSED_SQL)
        .bind(row_ids)
        .execute(&mut **tx)
        .await
        .map_postgres_err()?;
    Ok(())
}

pub(in crate::usage) async fn cleanup_processed_usage_counter_deltas_with_pool(
    pool: &PgPool,
    cutoff_unix_secs: u64,
    batch_size: usize,
) -> Result<usize, DataLayerError> {
    if batch_size == 0 {
        return Ok(0);
    }
    let cutoff = i64::try_from(cutoff_unix_secs).map_err(|_| {
        DataLayerError::InvalidInput(format!(
            "usage counter cleanup cutoff exceeds i64: {cutoff_unix_secs}"
        ))
    })?;
    let limit = i64::try_from(batch_size).map_err(|_| {
        DataLayerError::InvalidInput(format!(
            "usage counter cleanup batch size is out of range: {batch_size}"
        ))
    })?;

    let deleted = sqlx::query(DELETE_PROCESSED_USAGE_COUNTER_DELTAS_SQL)
        .bind(cutoff)
        .bind(limit)
        .execute(pool)
        .await
        .map_postgres_err()?
        .rows_affected();
    Ok(usize::try_from(deleted).unwrap_or(usize::MAX))
}

async fn apply_api_key_usage_delta_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    api_key_id: &str,
    delta: &ApiKeyUsageDelta,
) -> Result<(), DataLayerError> {
    if api_key_id.trim().is_empty() {
        return Ok(());
    }
    if delta.is_noop() {
        return Ok(());
    }

    let total_cost_usd_delta = if delta.total_cost_usd.is_finite() {
        delta.total_cost_usd
    } else {
        0.0
    };

    sqlx::query(APPLY_API_KEY_USAGE_DELTA_SQL)
        .bind(api_key_id)
        .bind(delta.total_requests)
        .bind(delta.total_tokens)
        .bind(total_cost_usd_delta)
        .bind(
            delta
                .candidate_last_used_at_unix_secs
                .map(|value| value as f64),
        )
        .bind(
            delta
                .removed_last_used_at_unix_secs
                .map(|value| value as f64),
        )
        .execute(&mut **tx)
        .await
        .map_postgres_err()?;
    Ok(())
}

async fn apply_global_model_usage_delta_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    model: &str,
    delta: &ModelUsageDelta,
) -> Result<(), DataLayerError> {
    if model.trim().is_empty() {
        return Ok(());
    }
    if delta.is_noop() {
        return Ok(());
    }

    sqlx::query(APPLY_GLOBAL_MODEL_USAGE_DELTA_SQL)
        .bind(model)
        .bind(delta.request_count)
        .execute(&mut **tx)
        .await
        .map_postgres_err()?;
    Ok(())
}

pub(in crate::usage) async fn apply_provider_api_key_main_usage_delta_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    key_id: &str,
    delta: &ProviderApiKeyUsageDelta,
) -> Result<(), DataLayerError> {
    if key_id.trim().is_empty() {
        return Ok(());
    }
    if delta.is_noop() {
        return Ok(());
    }

    let total_cost_usd_delta = if delta.total_cost_usd.is_finite() {
        delta.total_cost_usd
    } else {
        0.0
    };

    sqlx::query(APPLY_PROVIDER_API_KEY_USAGE_DELTA_SQL)
        .bind(key_id)
        .bind(delta.request_count)
        .bind(delta.success_count)
        .bind(delta.error_count)
        .bind(delta.total_tokens)
        .bind(total_cost_usd_delta)
        .bind(delta.total_response_time_ms)
        .bind(
            delta
                .candidate_last_used_at_unix_secs
                .map(|value| value as f64),
        )
        .bind(
            delta
                .removed_last_used_at_unix_secs
                .map(|value| value as f64),
        )
        .execute(&mut **tx)
        .await
        .map_postgres_err()?;
    Ok(())
}

pub(in crate::usage) async fn apply_provider_monthly_usage_delta_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    provider_id: &str,
    total_cost_usd_delta: f64,
) -> Result<(), DataLayerError> {
    if provider_id.trim().is_empty() || total_cost_usd_delta == 0.0 {
        return Ok(());
    }
    if !total_cost_usd_delta.is_finite() {
        return Err(DataLayerError::UnexpectedValue(format!(
            "providers.monthly_used_usd delta is not finite for {provider_id}"
        )));
    }

    sqlx::query(APPLY_PROVIDER_MONTHLY_USAGE_DELTA_SQL)
        .bind(provider_id)
        .bind(total_cost_usd_delta)
        .execute(&mut **tx)
        .await
        .map_postgres_err()?;
    Ok(())
}

async fn apply_proxy_node_counter_delta_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    node_id: &str,
    tunnel_generation: &str,
    delta: &ProxyNodeCounterDelta,
) -> Result<(), DataLayerError> {
    if delta.is_noop() || node_id.trim().is_empty() || tunnel_generation.trim().is_empty() {
        return Ok(());
    }

    sqlx::query(APPLY_PROXY_NODE_COUNTER_DELTA_SQL)
        .bind(node_id)
        .bind(delta.total_requests_delta)
        .bind(delta.failed_requests_delta)
        .bind(delta.dns_failures_delta)
        .bind(delta.stream_errors_delta)
        .bind(tunnel_generation)
        .execute(&mut **tx)
        .await
        .map_postgres_err()?;
    Ok(())
}

async fn apply_management_token_counter_delta_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    token_id: &str,
    delta: &ManagementTokenCounterDelta,
) -> Result<(), DataLayerError> {
    if delta.is_noop() || token_id.trim().is_empty() {
        return Ok(());
    }
    let last_used_at = delta.last_used_at_unix_secs.map(|value| value as f64);

    sqlx::query(APPLY_MANAGEMENT_TOKEN_COUNTER_DELTA_SQL)
        .bind(token_id)
        .bind(delta.usage_count_delta)
        .bind(last_used_at)
        .bind(delta.last_used_ip.as_deref())
        .execute(&mut **tx)
        .await
        .map_postgres_err()?;
    Ok(())
}

async fn apply_api_key_last_used_delta_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    api_key_id: &str,
    delta: &ApiKeyLastUsedDelta,
) -> Result<(), DataLayerError> {
    if delta.is_noop() || api_key_id.trim().is_empty() {
        return Ok(());
    }

    sqlx::query(APPLY_API_KEY_LAST_USED_DELTA_SQL)
        .bind(api_key_id)
        .bind(delta.last_used_at_unix_secs as f64)
        .execute(&mut **tx)
        .await
        .map_postgres_err()?;
    Ok(())
}

impl SqlxUsageReadRepository {
    pub async fn flush_usage_counter_deltas(
        &self,
        batch_size: usize,
    ) -> Result<UsageCounterFlushSummary, DataLayerError> {
        if batch_size == 0 {
            return Ok(UsageCounterFlushSummary::default());
        }
        let batch_size_i64 = i64::try_from(batch_size).map_err(|_| {
            DataLayerError::InvalidInput(format!(
                "usage counter flush batch size is out of range: {batch_size}"
            ))
        })?;

        self.tx_runner
            .run_read_write(|tx| {
                Box::pin(async move {
                    if !try_lock_usage_counter_flush_in_tx(tx).await? {
                        return Ok(UsageCounterFlushSummary::default());
                    }

                    let rows = claim_usage_counter_deltas_in_tx(tx, batch_size_i64).await?;
                    if rows.is_empty() {
                        return Ok(UsageCounterFlushSummary::default());
                    }

                    let row_ids = rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
                    let aggregates = UsageCounterDeltaAggregates::from_rows(&rows)?;

                    for (api_key_id, delta) in &aggregates.api_keys {
                        apply_api_key_usage_delta_in_tx(tx, api_key_id.as_str(), delta).await?;
                    }
                    for (model, delta) in &aggregates.models {
                        apply_global_model_usage_delta_in_tx(tx, model.as_str(), delta).await?;
                    }
                    for (key_id, delta) in &aggregates.provider_api_keys {
                        apply_provider_api_key_main_usage_delta_in_tx(tx, key_id.as_str(), delta)
                            .await?;
                    }
                    for (provider_id, delta) in &aggregates.provider_monthly {
                        apply_provider_monthly_usage_delta_in_tx(tx, provider_id.as_str(), *delta)
                            .await?;
                    }
                    for ((node_id, tunnel_generation), delta) in &aggregates.proxy_nodes {
                        apply_proxy_node_counter_delta_in_tx(
                            tx,
                            node_id.as_str(),
                            tunnel_generation.as_str(),
                            delta,
                        )
                        .await?;
                    }
                    for (token_id, delta) in &aggregates.management_tokens {
                        apply_management_token_counter_delta_in_tx(tx, token_id.as_str(), delta)
                            .await?;
                    }
                    for (api_key_id, delta) in &aggregates.api_key_last_used {
                        apply_api_key_last_used_delta_in_tx(tx, api_key_id.as_str(), delta).await?;
                    }

                    mark_usage_counter_deltas_processed_in_tx(tx, &row_ids).await?;

                    Ok(UsageCounterFlushSummary {
                        rows_claimed: rows.len(),
                        api_key_targets: aggregates.api_keys.len(),
                        provider_api_key_targets: aggregates.provider_api_keys.len(),
                        model_targets: aggregates.models.len(),
                        provider_monthly_targets: aggregates.provider_monthly.len(),
                        proxy_node_targets: aggregates.proxy_nodes.len(),
                        management_token_targets: aggregates.management_tokens.len(),
                        api_key_last_used_targets: aggregates.api_key_last_used.len(),
                    })
                })
                    as BoxFuture<'_, Result<UsageCounterFlushSummary, DataLayerError>>
            })
            .await
    }
}
