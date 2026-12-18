use super::flush::cleanup_processed_usage_counter_deltas_with_pool;
use super::outbox::{insert_usage_counter_delta_in_tx, UsageCounterDeltaInsert};
use super::queries::{
    USAGE_COUNTER_KIND_API_KEY_LAST_USED, USAGE_COUNTER_KIND_MANAGEMENT_TOKEN,
    USAGE_COUNTER_KIND_PROXY_NODE,
};
use crate::error::SqlxResultExt;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    ApiKeyLastUsedDelta, ManagementTokenCounterDelta, ProxyNodeCounterDelta,
};
use aether_data_contracts::DataLayerError;
use futures_util::future::BoxFuture;
use uuid::Uuid;

impl SqlxUsageReadRepository {
    pub async fn enqueue_proxy_node_counter_delta(
        &self,
        delta: ProxyNodeCounterDelta,
    ) -> Result<bool, DataLayerError> {
        if delta.is_noop() {
            return Ok(false);
        }
        let Some(expected_tunnel_generation) = delta
            .expected_tunnel_generation
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .filter(|value| value.len() <= 64)
            .map(ToOwned::to_owned)
        else {
            // Do not turn a bare node id into an implicit current-incarnation
            // binding. Missing fences are rejected so stale plans fail closed.
            return Ok(false);
        };
        let node_id = delta.node_id.trim().to_string();
        let request_id = format!("proxy_node:{node_id}:{}", Uuid::new_v4());
        self.tx_runner
            .run_read_write(|tx| {
                Box::pin(async move {
                    // Keep the parent lookup lock-free because flush claims
                    // outbox rows before updating proxy_nodes. The generation
                    // is persisted in the outbox row and checked again by the
                    // flush UPDATE, so id reuse can only retire this delta.
                    let tunnel_generation: Option<String> = sqlx::query_scalar(
                        "SELECT tunnel_generation FROM proxy_nodes WHERE id = $1 AND tunnel_generation = $2 LIMIT 1",
                    )
                    .bind(&node_id)
                    .bind(&expected_tunnel_generation)
                    .fetch_optional(&mut **tx)
                    .await
                    .map_postgres_err()?;
                    let Some(_tunnel_generation) = tunnel_generation
                        .as_deref()
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(ToOwned::to_owned)
                    else {
                        return Ok(false);
                    };
                    insert_usage_counter_delta_in_tx(
                        tx,
                        UsageCounterDeltaInsert {
                            request_id: &request_id,
                            kind: USAGE_COUNTER_KIND_PROXY_NODE,
                            target_id: &node_id,
                            target_tunnel_generation: Some(&expected_tunnel_generation),
                            request_count_delta: 0,
                            total_requests_delta: delta.total_requests_delta,
                            success_count_delta: 0,
                            error_count_delta: delta.failed_requests_delta,
                            dns_failures_delta: delta.dns_failures_delta,
                            stream_errors_delta: delta.stream_errors_delta,
                            total_tokens_delta: 0,
                            total_cost_usd_delta: 0.0,
                            total_response_time_ms_delta: 0,
                            last_used_at_unix_secs: None,
                            last_used_ip: None,
                            candidate_last_used_at_unix_secs: None,
                            removed_last_used_at_unix_secs: None,
                            usage_created_at_unix_secs: None,
                        },
                    )
                    .await?;
                    Ok(true)
                }) as BoxFuture<'_, Result<bool, DataLayerError>>
            })
            .await
    }

    pub async fn enqueue_management_token_counter_delta(
        &self,
        delta: ManagementTokenCounterDelta,
    ) -> Result<bool, DataLayerError> {
        if delta.is_noop() {
            return Ok(false);
        }
        let token_id = delta.token_id.trim().to_string();
        let last_used_ip = delta
            .last_used_ip
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
        let last_used_at = delta
            .last_used_at_unix_secs
            .unwrap_or_else(|| chrono::Utc::now().timestamp().max(0) as u64);
        let request_id = format!("management_token:{token_id}:{}", Uuid::new_v4());
        self.tx_runner
            .run_read_write(|tx| {
                Box::pin(async move {
                    insert_usage_counter_delta_in_tx(
                        tx,
                        UsageCounterDeltaInsert {
                            request_id: &request_id,
                            kind: USAGE_COUNTER_KIND_MANAGEMENT_TOKEN,
                            target_id: &token_id,
                            target_tunnel_generation: None,
                            request_count_delta: delta.usage_count_delta,
                            total_requests_delta: 0,
                            success_count_delta: 0,
                            error_count_delta: 0,
                            dns_failures_delta: 0,
                            stream_errors_delta: 0,
                            total_tokens_delta: 0,
                            total_cost_usd_delta: 0.0,
                            total_response_time_ms_delta: 0,
                            last_used_at_unix_secs: Some(last_used_at),
                            last_used_ip: last_used_ip.as_deref(),
                            candidate_last_used_at_unix_secs: None,
                            removed_last_used_at_unix_secs: None,
                            usage_created_at_unix_secs: None,
                        },
                    )
                    .await?;
                    Ok(true)
                }) as BoxFuture<'_, Result<bool, DataLayerError>>
            })
            .await
    }

    pub async fn enqueue_api_key_last_used_delta(
        &self,
        delta: ApiKeyLastUsedDelta,
    ) -> Result<bool, DataLayerError> {
        if delta.is_noop() {
            return Ok(false);
        }
        let api_key_id = delta.api_key_id.trim().to_string();
        let request_id = format!("api_key_last_used:{api_key_id}:{}", Uuid::new_v4());
        self.tx_runner
            .run_read_write(|tx| {
                Box::pin(async move {
                    insert_usage_counter_delta_in_tx(
                        tx,
                        UsageCounterDeltaInsert {
                            request_id: &request_id,
                            kind: USAGE_COUNTER_KIND_API_KEY_LAST_USED,
                            target_id: &api_key_id,
                            target_tunnel_generation: None,
                            request_count_delta: 0,
                            total_requests_delta: 0,
                            success_count_delta: 0,
                            error_count_delta: 0,
                            dns_failures_delta: 0,
                            stream_errors_delta: 0,
                            total_tokens_delta: 0,
                            total_cost_usd_delta: 0.0,
                            total_response_time_ms_delta: 0,
                            last_used_at_unix_secs: Some(delta.last_used_at_unix_secs),
                            last_used_ip: None,
                            candidate_last_used_at_unix_secs: None,
                            removed_last_used_at_unix_secs: None,
                            usage_created_at_unix_secs: None,
                        },
                    )
                    .await?;
                    Ok(true)
                }) as BoxFuture<'_, Result<bool, DataLayerError>>
            })
            .await
    }

    pub async fn cleanup_processed_usage_counter_deltas(
        &self,
        cutoff_unix_secs: u64,
        batch_size: usize,
    ) -> Result<usize, DataLayerError> {
        cleanup_processed_usage_counter_deltas_with_pool(&self.pool, cutoff_unix_secs, batch_size)
            .await
    }
}
