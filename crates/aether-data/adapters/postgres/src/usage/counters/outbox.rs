use super::queries::{
    INSERT_USAGE_COUNTER_DELTAS_PREFIX_SQL, INSERT_USAGE_COUNTER_DELTA_SQL,
    USAGE_COUNTER_DELTA_INSERT_BATCH_SIZE, USAGE_COUNTER_KIND_API_KEY, USAGE_COUNTER_KIND_MODEL,
    USAGE_COUNTER_KIND_PROVIDER_API_KEY,
};
use crate::error::SqlxResultExt;
use crate::usage::mapping::numeric::optional_unix_secs_to_i64;
use aether_data_contracts::repository::usage::{
    ApiKeyUsageDelta, ModelUsageDelta, ProviderApiKeyUsageDelta,
};
use aether_data_contracts::DataLayerError;
use sqlx::{Postgres, QueryBuilder};
use uuid::Uuid;

pub(in crate::usage) async fn enqueue_api_key_usage_delta_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    request_id: &str,
    api_key_id: &str,
    delta: &ApiKeyUsageDelta,
) -> Result<(), DataLayerError> {
    if api_key_id.trim().is_empty() || delta.is_noop() {
        return Ok(());
    }
    let total_cost_usd_delta = if delta.total_cost_usd.is_finite() {
        delta.total_cost_usd
    } else {
        0.0
    };
    insert_usage_counter_delta_in_tx(
        tx,
        UsageCounterDeltaInsert {
            request_id,
            kind: USAGE_COUNTER_KIND_API_KEY,
            target_id: api_key_id,
            target_tunnel_generation: None,
            request_count_delta: 0,
            total_requests_delta: delta.total_requests,
            success_count_delta: 0,
            error_count_delta: 0,
            dns_failures_delta: 0,
            stream_errors_delta: 0,
            total_tokens_delta: delta.total_tokens,
            total_cost_usd_delta,
            total_response_time_ms_delta: 0,
            last_used_at_unix_secs: None,
            last_used_ip: None,
            candidate_last_used_at_unix_secs: delta.candidate_last_used_at_unix_secs,
            removed_last_used_at_unix_secs: delta.removed_last_used_at_unix_secs,
            usage_created_at_unix_secs: None,
        },
    )
    .await
}

pub(in crate::usage) async fn enqueue_model_usage_delta_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    request_id: &str,
    model: &str,
    delta: &ModelUsageDelta,
) -> Result<(), DataLayerError> {
    if model.trim().is_empty() || delta.is_noop() {
        return Ok(());
    }
    insert_usage_counter_delta_in_tx(
        tx,
        UsageCounterDeltaInsert {
            request_id,
            kind: USAGE_COUNTER_KIND_MODEL,
            target_id: model,
            target_tunnel_generation: None,
            request_count_delta: delta.request_count,
            total_requests_delta: 0,
            success_count_delta: 0,
            error_count_delta: 0,
            dns_failures_delta: 0,
            stream_errors_delta: 0,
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
    .await
}

pub(in crate::usage) async fn enqueue_provider_api_key_usage_delta_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    request_id: &str,
    key_id: &str,
    delta: &ProviderApiKeyUsageDelta,
) -> Result<(), DataLayerError> {
    if key_id.trim().is_empty() || delta.is_noop() {
        return Ok(());
    }
    let total_cost_usd_delta = if delta.total_cost_usd.is_finite() {
        delta.total_cost_usd
    } else {
        0.0
    };
    insert_usage_counter_delta_in_tx(
        tx,
        UsageCounterDeltaInsert {
            request_id,
            kind: USAGE_COUNTER_KIND_PROVIDER_API_KEY,
            target_id: key_id,
            target_tunnel_generation: None,
            request_count_delta: delta.request_count,
            total_requests_delta: 0,
            success_count_delta: delta.success_count,
            error_count_delta: delta.error_count,
            dns_failures_delta: 0,
            stream_errors_delta: 0,
            total_tokens_delta: delta.total_tokens,
            total_cost_usd_delta,
            total_response_time_ms_delta: delta.total_response_time_ms,
            last_used_at_unix_secs: None,
            last_used_ip: None,
            candidate_last_used_at_unix_secs: delta.candidate_last_used_at_unix_secs,
            removed_last_used_at_unix_secs: delta.removed_last_used_at_unix_secs,
            usage_created_at_unix_secs: delta.usage_created_at_unix_secs,
        },
    )
    .await
}

pub(in crate::usage) struct UsageCounterDeltaInsert<'a> {
    pub(in crate::usage) request_id: &'a str,
    pub(in crate::usage) kind: &'a str,
    pub(in crate::usage) target_id: &'a str,
    pub(in crate::usage) target_tunnel_generation: Option<&'a str>,
    pub(in crate::usage) request_count_delta: i64,
    pub(in crate::usage) total_requests_delta: i64,
    pub(in crate::usage) success_count_delta: i64,
    pub(in crate::usage) error_count_delta: i64,
    pub(in crate::usage) dns_failures_delta: i64,
    pub(in crate::usage) stream_errors_delta: i64,
    pub(in crate::usage) total_tokens_delta: i64,
    pub(in crate::usage) total_cost_usd_delta: f64,
    pub(in crate::usage) total_response_time_ms_delta: i64,
    pub(in crate::usage) last_used_at_unix_secs: Option<u64>,
    pub(in crate::usage) last_used_ip: Option<&'a str>,
    pub(in crate::usage) candidate_last_used_at_unix_secs: Option<u64>,
    pub(in crate::usage) removed_last_used_at_unix_secs: Option<u64>,
    pub(in crate::usage) usage_created_at_unix_secs: Option<u64>,
}

#[derive(Debug)]
pub(in crate::usage) struct PreparedUsageCounterDeltaInsert {
    pub(in crate::usage) id: String,
    pub(in crate::usage) request_id: String,
    pub(in crate::usage) kind: String,
    pub(in crate::usage) target_id: String,
    pub(in crate::usage) target_tunnel_generation: Option<String>,
    pub(in crate::usage) request_count_delta: i64,
    pub(in crate::usage) total_requests_delta: i64,
    pub(in crate::usage) success_count_delta: i64,
    pub(in crate::usage) error_count_delta: i64,
    pub(in crate::usage) dns_failures_delta: i64,
    pub(in crate::usage) stream_errors_delta: i64,
    pub(in crate::usage) total_tokens_delta: i64,
    pub(in crate::usage) total_cost_usd_delta: f64,
    pub(in crate::usage) total_response_time_ms_delta: i64,
    pub(in crate::usage) last_used_at_unix_secs: Option<i64>,
    pub(in crate::usage) last_used_ip: Option<String>,
    pub(in crate::usage) candidate_last_used_at_unix_secs: Option<i64>,
    pub(in crate::usage) removed_last_used_at_unix_secs: Option<i64>,
    pub(in crate::usage) usage_created_at_unix_secs: Option<i64>,
}

pub(in crate::usage) fn prepare_usage_counter_delta_insert(
    input: UsageCounterDeltaInsert<'_>,
) -> Result<Option<PreparedUsageCounterDeltaInsert>, DataLayerError> {
    let request_id = input.request_id.trim();
    let target_id = input.target_id.trim();
    if request_id.is_empty() || target_id.is_empty() {
        return Ok(None);
    }
    let candidate_last_used_at_unix_secs = optional_unix_secs_to_i64(
        "usage counter candidate_last_used_at_unix_secs",
        input.candidate_last_used_at_unix_secs,
    )?;
    let removed_last_used_at_unix_secs = optional_unix_secs_to_i64(
        "usage counter removed_last_used_at_unix_secs",
        input.removed_last_used_at_unix_secs,
    )?;
    let usage_created_at_unix_secs = optional_unix_secs_to_i64(
        "usage counter usage_created_at_unix_secs",
        input.usage_created_at_unix_secs,
    )?;
    let last_used_at_unix_secs = optional_unix_secs_to_i64(
        "usage counter last_used_at_unix_secs",
        input.last_used_at_unix_secs,
    )?;
    let total_cost_usd_delta = if input.total_cost_usd_delta.is_finite() {
        input.total_cost_usd_delta
    } else {
        0.0
    };

    Ok(Some(PreparedUsageCounterDeltaInsert {
        id: Uuid::new_v4().to_string(),
        request_id: request_id.to_string(),
        kind: input.kind.to_string(),
        target_id: target_id.to_string(),
        target_tunnel_generation: input
            .target_tunnel_generation
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned),
        request_count_delta: input.request_count_delta,
        total_requests_delta: input.total_requests_delta,
        success_count_delta: input.success_count_delta,
        error_count_delta: input.error_count_delta,
        dns_failures_delta: input.dns_failures_delta,
        stream_errors_delta: input.stream_errors_delta,
        total_tokens_delta: input.total_tokens_delta,
        total_cost_usd_delta,
        total_response_time_ms_delta: input.total_response_time_ms_delta,
        last_used_at_unix_secs,
        last_used_ip: input
            .last_used_ip
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned),
        candidate_last_used_at_unix_secs,
        removed_last_used_at_unix_secs,
        usage_created_at_unix_secs,
    }))
}

pub(in crate::usage) async fn insert_usage_counter_delta_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    input: UsageCounterDeltaInsert<'_>,
) -> Result<(), DataLayerError> {
    let Some(input) = prepare_usage_counter_delta_insert(input)? else {
        return Ok(());
    };

    sqlx::query(INSERT_USAGE_COUNTER_DELTA_SQL)
        .bind(input.id)
        .bind(input.request_id)
        .bind(input.kind)
        .bind(input.target_id)
        .bind(input.target_tunnel_generation)
        .bind(input.request_count_delta)
        .bind(input.total_requests_delta)
        .bind(input.success_count_delta)
        .bind(input.error_count_delta)
        .bind(input.dns_failures_delta)
        .bind(input.stream_errors_delta)
        .bind(input.total_tokens_delta)
        .bind(input.total_cost_usd_delta)
        .bind(input.total_response_time_ms_delta)
        .bind(input.last_used_at_unix_secs)
        .bind(input.last_used_ip)
        .bind(input.candidate_last_used_at_unix_secs)
        .bind(input.removed_last_used_at_unix_secs)
        .bind(input.usage_created_at_unix_secs)
        .execute(&mut **tx)
        .await
        .map_postgres_err()?;
    Ok(())
}

pub(in crate::usage) async fn insert_usage_counter_deltas_batch_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    inputs: &[PreparedUsageCounterDeltaInsert],
) -> Result<(), DataLayerError> {
    for chunk in inputs.chunks(USAGE_COUNTER_DELTA_INSERT_BATCH_SIZE) {
        let mut builder = QueryBuilder::<Postgres>::new(INSERT_USAGE_COUNTER_DELTAS_PREFIX_SQL);
        builder.push_values(chunk, |mut values, input| {
            values
                .push_bind(input.id.clone())
                .push_bind(input.request_id.clone())
                .push_bind(input.kind.clone())
                .push_bind(input.target_id.clone())
                .push_bind(input.target_tunnel_generation.clone())
                .push_bind(input.request_count_delta)
                .push_bind(input.total_requests_delta)
                .push_bind(input.success_count_delta)
                .push_bind(input.error_count_delta)
                .push_bind(input.dns_failures_delta)
                .push_bind(input.stream_errors_delta)
                .push_bind(input.total_tokens_delta)
                .push_bind(input.total_cost_usd_delta)
                .push_bind(input.total_response_time_ms_delta)
                .push_bind(input.last_used_at_unix_secs)
                .push_bind(input.last_used_ip.clone())
                .push_bind(input.candidate_last_used_at_unix_secs)
                .push_bind(input.removed_last_used_at_unix_secs)
                .push_bind(input.usage_created_at_unix_secs);
        });
        builder
            .build()
            .execute(&mut **tx)
            .await
            .map_postgres_err()?;
    }
    Ok(())
}
