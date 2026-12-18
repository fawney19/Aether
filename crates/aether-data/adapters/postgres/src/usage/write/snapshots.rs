use crate::error::SqlxResultExt;
use crate::usage::mapping::bodies::{
    usage_body_capture_state_bind_text, UsageBodyStorage, UsageHttpAuditHeaders,
    UsageHttpAuditRefs, UsageHttpAuditStates,
};
use crate::usage::mapping::numeric::to_i32;
use crate::usage::mapping::snapshots::{UsageRoutingSnapshot, UsageSettlementPricingSnapshot};
use aether_data_contracts::repository::usage::{usage_body_ref, UsageBodyField};
use aether_data_contracts::DataLayerError;
use serde_json::Value;
use sqlx::Postgres;

const DELETE_USAGE_BODY_BLOB_SQL: &str = include_str!("../queries/delete_usage_body_blob_sql.sql");

pub(in crate::usage) const UPSERT_USAGE_ROUTING_SNAPSHOT_SQL: &str =
    include_str!("../queries/upsert_usage_routing_snapshot_sql.sql");
pub(in crate::usage) const UPSERT_USAGE_HTTP_AUDIT_SQL: &str =
    include_str!("../queries/upsert_usage_http_audit_sql.sql");
pub(in crate::usage) const UPSERT_USAGE_BODY_BLOB_SQL: &str =
    include_str!("../queries/upsert_usage_body_blob_sql.sql");
pub(in crate::usage) const UPSERT_USAGE_SETTLEMENT_PRICING_SNAPSHOT_SQL: &str =
    include_str!("../queries/upsert_usage_settlement_pricing_snapshot_sql.sql");

pub(in crate::usage) async fn sync_usage_body_blob_storage<'e, E>(
    executor: E,
    request_id: &str,
    field: UsageBodyField,
    value: Option<&Value>,
    storage: &UsageBodyStorage,
    clear_existing: bool,
) -> Result<(), DataLayerError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let body_ref = usage_body_ref(request_id, field);
    if clear_existing {
        sqlx::query(DELETE_USAGE_BODY_BLOB_SQL)
            .bind(&body_ref)
            .execute(executor)
            .await
            .map_postgres_err()?;
    } else if let Some(payload_gzip) = storage.detached_blob_bytes.as_ref() {
        sqlx::query(UPSERT_USAGE_BODY_BLOB_SQL)
            .bind(&body_ref)
            .bind(request_id)
            .bind(field.as_storage_field())
            .bind(payload_gzip)
            .execute(executor)
            .await
            .map_postgres_err()?;
    } else if value.is_some() {
        sqlx::query(DELETE_USAGE_BODY_BLOB_SQL)
            .bind(&body_ref)
            .execute(executor)
            .await
            .map_postgres_err()?;
    }
    Ok(())
}

pub(in crate::usage) async fn sync_usage_http_audit_storage<'e, E>(
    executor: E,
    request_id: &str,
    headers: &UsageHttpAuditHeaders<'_>,
    refs: &UsageHttpAuditRefs,
    states: &UsageHttpAuditStates,
    body_capture_mode: &str,
) -> Result<(), DataLayerError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    if !headers.any_present()
        && !refs.any_present()
        && !states.any_present()
        && body_capture_mode == "none"
    {
        return Ok(());
    }

    sqlx::query(UPSERT_USAGE_HTTP_AUDIT_SQL)
        .bind(request_id)
        .bind(headers.request_headers_json)
        .bind(headers.provider_request_headers_json)
        .bind(headers.response_headers_json)
        .bind(headers.client_response_headers_json)
        .bind(refs.request_body_ref.as_deref())
        .bind(refs.provider_request_body_ref.as_deref())
        .bind(refs.response_body_ref.as_deref())
        .bind(refs.client_response_body_ref.as_deref())
        .bind(usage_body_capture_state_bind_text(
            states.request_body_state,
        ))
        .bind(usage_body_capture_state_bind_text(
            states.provider_request_body_state,
        ))
        .bind(usage_body_capture_state_bind_text(
            states.response_body_state,
        ))
        .bind(usage_body_capture_state_bind_text(
            states.client_response_body_state,
        ))
        .bind(body_capture_mode)
        .execute(executor)
        .await
        .map_postgres_err()?;

    Ok(())
}

pub(in crate::usage) async fn sync_usage_routing_snapshot_storage<'e, E>(
    executor: E,
    request_id: &str,
    snapshot: &UsageRoutingSnapshot,
    replace_existing: bool,
) -> Result<(), DataLayerError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    if !snapshot.any_present() && !replace_existing {
        return Ok(());
    }

    sqlx::query(UPSERT_USAGE_ROUTING_SNAPSHOT_SQL)
        .bind(request_id)
        .bind(snapshot.candidate_id.as_deref())
        .bind(snapshot.candidate_index.map(to_i32).transpose()?)
        .bind(snapshot.key_name.as_deref())
        .bind(snapshot.planner_kind.as_deref())
        .bind(snapshot.route_family.as_deref())
        .bind(snapshot.route_kind.as_deref())
        .bind(snapshot.execution_path.as_deref())
        .bind(snapshot.local_execution_runtime_miss_reason.as_deref())
        .bind(snapshot.selected_provider_id.as_deref())
        .bind(snapshot.selected_endpoint_id.as_deref())
        .bind(snapshot.selected_provider_api_key_id.as_deref())
        .bind(snapshot.has_format_conversion)
        .bind(replace_existing)
        .execute(executor)
        .await
        .map_postgres_err()?;

    Ok(())
}

pub(in crate::usage) async fn sync_usage_settlement_pricing_snapshot_storage<'e, E>(
    executor: E,
    request_id: &str,
    snapshot: &UsageSettlementPricingSnapshot,
    replace_existing: bool,
) -> Result<(), DataLayerError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    if !snapshot.any_present() && !replace_existing {
        return Ok(());
    }

    sqlx::query(UPSERT_USAGE_SETTLEMENT_PRICING_SNAPSHOT_SQL)
        .bind(request_id)
        .bind(snapshot.billing_status.as_deref().unwrap_or("pending"))
        .bind(snapshot.billing_snapshot_schema_version.as_deref())
        .bind(snapshot.billing_snapshot_status.as_deref())
        .bind(snapshot.settlement_snapshot_schema_version.as_deref())
        .bind(snapshot.settlement_snapshot.as_ref())
        .bind(snapshot.billing_dimensions.as_ref())
        .bind(snapshot.billing_input_tokens)
        .bind(snapshot.billing_effective_input_tokens)
        .bind(snapshot.billing_output_tokens)
        .bind(snapshot.billing_cache_creation_tokens)
        .bind(snapshot.billing_cache_creation_5m_tokens)
        .bind(snapshot.billing_cache_creation_1h_tokens)
        .bind(snapshot.billing_cache_read_tokens)
        .bind(snapshot.billing_total_input_context)
        .bind(snapshot.billing_cache_creation_cost_usd)
        .bind(snapshot.billing_cache_read_cost_usd)
        .bind(snapshot.billing_total_cost_usd)
        .bind(snapshot.billing_actual_total_cost_usd)
        .bind(snapshot.billing_pricing_source.as_deref())
        .bind(snapshot.billing_rule_id.as_deref())
        .bind(snapshot.billing_rule_version.as_deref())
        .bind(snapshot.rate_multiplier)
        .bind(snapshot.is_free_tier)
        .bind(snapshot.input_price_per_1m)
        .bind(snapshot.output_price_per_1m)
        .bind(snapshot.cache_creation_price_per_1m)
        .bind(snapshot.cache_read_price_per_1m)
        .bind(snapshot.price_per_request)
        .bind(replace_existing)
        .execute(executor)
        .await
        .map_postgres_err()?;

    Ok(())
}
