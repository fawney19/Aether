use super::bodies::{
    parse_usage_body_capture_state, resolved_read_usage_body_ref, usage_json_column,
    UsageHttpAuditRefs, UsageHttpAuditStates,
};
use super::numeric::to_u64;
use super::snapshots::{
    attach_usage_settlement_pricing_snapshot_metadata, UsageRoutingSnapshot,
    UsageSettlementPricingSnapshot,
};
use crate::error::{postgres_error, SqlxResultExt};
use aether_data_contracts::repository::usage::{StoredRequestUsageAudit, UsageBodyField};
use aether_data_contracts::DataLayerError;
use serde_json::Value;
use sqlx::Row;

// Build the usage read model from the split storage layout.
//
// Query projections already prefer the newer audit/snapshot owners and only fall back to
// deprecated `public.usage` mirror columns for historical rows that predate the split schema.
//
// Some read paths intentionally project only the core usage fields. For the newer adjunct
// audit/snapshot columns, treat a missing projection the same as SQL NULL so older callers and
// partial rollouts do not fail the whole read.
fn row_try_get_optional<T>(
    row: &sqlx::postgres::PgRow,
    column: &str,
) -> Result<Option<T>, DataLayerError>
where
    for<'r> T: sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres>,
{
    match row.try_get::<Option<T>, _>(column) {
        Ok(value) => Ok(value),
        Err(sqlx::Error::ColumnNotFound(_)) => Ok(None),
        Err(error) => Err(postgres_error(error)),
    }
}

pub(in crate::usage) fn map_usage_row(
    row: &sqlx::postgres::PgRow,
    resolve_compressed_bodies: bool,
) -> Result<StoredRequestUsageAudit, DataLayerError> {
    let mut usage = StoredRequestUsageAudit::new(
        row.try_get("id").map_postgres_err()?,
        row.try_get("request_id").map_postgres_err()?,
        row.try_get("user_id").map_postgres_err()?,
        row.try_get("api_key_id").map_postgres_err()?,
        row.try_get("username").map_postgres_err()?,
        row.try_get("api_key_name").map_postgres_err()?,
        row.try_get("provider_name").map_postgres_err()?,
        row.try_get("model").map_postgres_err()?,
        row.try_get("target_model").map_postgres_err()?,
        row.try_get("provider_id").map_postgres_err()?,
        row.try_get("provider_endpoint_id").map_postgres_err()?,
        row.try_get("provider_api_key_id").map_postgres_err()?,
        row.try_get("request_type").map_postgres_err()?,
        row.try_get("api_format").map_postgres_err()?,
        row.try_get("api_family").map_postgres_err()?,
        row.try_get("endpoint_kind").map_postgres_err()?,
        row.try_get("endpoint_api_format").map_postgres_err()?,
        row.try_get("provider_api_family").map_postgres_err()?,
        row.try_get("provider_endpoint_kind").map_postgres_err()?,
        row.try_get("has_format_conversion").map_postgres_err()?,
        row.try_get("is_stream").map_postgres_err()?,
        row.try_get("input_tokens").map_postgres_err()?,
        row.try_get("output_tokens").map_postgres_err()?,
        row.try_get("total_tokens").map_postgres_err()?,
        row.try_get("total_cost_usd").map_postgres_err()?,
        row.try_get("actual_total_cost_usd").map_postgres_err()?,
        row.try_get("status_code").map_postgres_err()?,
        row.try_get("error_message").map_postgres_err()?,
        row.try_get("error_category").map_postgres_err()?,
        row.try_get("response_time_ms").map_postgres_err()?,
        row.try_get("first_byte_time_ms").map_postgres_err()?,
        row.try_get("status").map_postgres_err()?,
        row.try_get("billing_status").map_postgres_err()?,
        row.try_get("created_at_unix_ms").map_postgres_err()?,
        row.try_get("updated_at_unix_secs").map_postgres_err()?,
        row.try_get("finalized_at_unix_secs").map_postgres_err()?,
    )?;
    usage.cache_creation_input_tokens = row
        .try_get::<Option<i32>, _>("cache_creation_input_tokens")
        .map_postgres_err()?
        .map(|value| to_u64(value, "usage.cache_creation_input_tokens"))
        .transpose()?
        .unwrap_or_default();
    usage.cache_creation_ephemeral_5m_input_tokens = row
        .try_get::<Option<i32>, _>("cache_creation_ephemeral_5m_input_tokens")
        .map_postgres_err()?
        .map(|value| to_u64(value, "usage.cache_creation_ephemeral_5m_input_tokens"))
        .transpose()?
        .unwrap_or_default();
    usage.cache_creation_ephemeral_1h_input_tokens = row
        .try_get::<Option<i32>, _>("cache_creation_ephemeral_1h_input_tokens")
        .map_postgres_err()?
        .map(|value| to_u64(value, "usage.cache_creation_ephemeral_1h_input_tokens"))
        .transpose()?
        .unwrap_or_default();
    usage.cache_read_input_tokens = row
        .try_get::<Option<i32>, _>("cache_read_input_tokens")
        .map_postgres_err()?
        .map(|value| to_u64(value, "usage.cache_read_input_tokens"))
        .transpose()?
        .unwrap_or_default();
    usage.cache_creation_cost_usd = row
        .try_get::<f64, _>("cache_creation_cost_usd")
        .map_postgres_err()?;
    usage.cache_read_cost_usd = row
        .try_get::<f64, _>("cache_read_cost_usd")
        .map_postgres_err()?;
    usage.output_price_per_1m = row.try_get("output_price_per_1m").map_postgres_err()?;
    usage.client_family = row
        .try_get::<Option<String>, _>("client_family")
        .map_postgres_err()?;
    usage.request_headers = row.try_get("request_headers").map_postgres_err()?;
    let request_body = usage_json_column(
        row,
        "request_body",
        "request_body_compressed",
        resolve_compressed_bodies,
    )?;
    usage.provider_request_headers = row.try_get("provider_request_headers").map_postgres_err()?;
    let provider_request_body = usage_json_column(
        row,
        "provider_request_body",
        "provider_request_body_compressed",
        resolve_compressed_bodies,
    )?;
    usage.response_headers = row.try_get("response_headers").map_postgres_err()?;
    let response_body = usage_json_column(
        row,
        "response_body",
        "response_body_compressed",
        resolve_compressed_bodies,
    )?;
    usage.client_response_headers = row.try_get("client_response_headers").map_postgres_err()?;
    let client_response_body = usage_json_column(
        row,
        "client_response_body",
        "client_response_body_compressed",
        resolve_compressed_bodies,
    )?;
    let request_metadata: Option<Value> = row.try_get("request_metadata").map_postgres_err()?;
    let http_audit_refs = UsageHttpAuditRefs {
        request_body_ref: row_try_get_optional(row, "http_request_body_ref")?,
        provider_request_body_ref: row_try_get_optional(row, "http_provider_request_body_ref")?,
        response_body_ref: row_try_get_optional(row, "http_response_body_ref")?,
        client_response_body_ref: row_try_get_optional(row, "http_client_response_body_ref")?,
    };
    let http_audit_states = UsageHttpAuditStates {
        request_body_state: row_try_get_optional::<String>(row, "http_request_body_state")?
            .as_deref()
            .and_then(parse_usage_body_capture_state),
        provider_request_body_state: row_try_get_optional::<String>(
            row,
            "http_provider_request_body_state",
        )?
        .as_deref()
        .and_then(parse_usage_body_capture_state),
        response_body_state: row_try_get_optional::<String>(row, "http_response_body_state")?
            .as_deref()
            .and_then(parse_usage_body_capture_state),
        client_response_body_state: row_try_get_optional::<String>(
            row,
            "http_client_response_body_state",
        )?
        .as_deref()
        .and_then(parse_usage_body_capture_state),
    };
    let routing_snapshot = usage_routing_snapshot_from_row(row)?;
    let settlement_pricing_snapshot = usage_settlement_pricing_snapshot_from_row(row)?;
    usage.request_body = request_body.value;
    usage.provider_request_body = provider_request_body.value;
    usage.response_body = response_body.value;
    usage.client_response_body = client_response_body.value;
    let request_metadata_object = request_metadata.as_ref().and_then(Value::as_object);
    usage.request_body_ref = resolved_read_usage_body_ref(
        None,
        request_metadata_object,
        &usage.request_id,
        UsageBodyField::RequestBody,
        request_body.has_compressed_storage,
        http_audit_refs.request_body_ref.as_deref(),
    );
    usage.provider_request_body_ref = resolved_read_usage_body_ref(
        None,
        request_metadata_object,
        &usage.request_id,
        UsageBodyField::ProviderRequestBody,
        provider_request_body.has_compressed_storage,
        http_audit_refs.provider_request_body_ref.as_deref(),
    );
    usage.response_body_ref = resolved_read_usage_body_ref(
        None,
        request_metadata_object,
        &usage.request_id,
        UsageBodyField::ResponseBody,
        response_body.has_compressed_storage,
        http_audit_refs.response_body_ref.as_deref(),
    );
    usage.client_response_body_ref = resolved_read_usage_body_ref(
        None,
        request_metadata_object,
        &usage.request_id,
        UsageBodyField::ClientResponseBody,
        client_response_body.has_compressed_storage,
        http_audit_refs.client_response_body_ref.as_deref(),
    );
    usage.request_body_state = http_audit_states.request_body_state;
    usage.provider_request_body_state = http_audit_states.provider_request_body_state;
    usage.response_body_state = http_audit_states.response_body_state;
    usage.client_response_body_state = http_audit_states.client_response_body_state;
    usage.candidate_id = routing_snapshot.candidate_id.clone();
    usage.candidate_index = routing_snapshot.candidate_index;
    usage.key_name = routing_snapshot.key_name.clone();
    usage.planner_kind = routing_snapshot.planner_kind.clone();
    usage.route_family = routing_snapshot.route_family.clone();
    usage.route_kind = routing_snapshot.route_kind.clone();
    usage.execution_path = routing_snapshot.execution_path.clone();
    usage.local_execution_runtime_miss_reason =
        routing_snapshot.local_execution_runtime_miss_reason.clone();
    usage.request_metadata = attach_usage_settlement_pricing_snapshot_metadata(
        request_metadata,
        &settlement_pricing_snapshot,
    );
    Ok(usage)
}

pub(in crate::usage) fn shallow_usage_body_projection_sql(sql: &str) -> String {
    let replacements = [
        ("\"usage\".request_body,", "NULL::json AS request_body,"),
        (
            "\"usage\".request_body_compressed,",
            "CASE WHEN \"usage\".request_body_compressed IS NULL THEN NULL ELSE ''::bytea END AS request_body_compressed,",
        ),
        (
            "\"usage\".provider_request_body,",
            "NULL::json AS provider_request_body,",
        ),
        (
            "\"usage\".provider_request_body_compressed,",
            "CASE WHEN \"usage\".provider_request_body_compressed IS NULL THEN NULL ELSE ''::bytea END AS provider_request_body_compressed,",
        ),
        ("\"usage\".response_body,", "NULL::json AS response_body,"),
        (
            "\"usage\".response_body_compressed,",
            "CASE WHEN \"usage\".response_body_compressed IS NULL THEN NULL ELSE ''::bytea END AS response_body_compressed,",
        ),
        (
            "\"usage\".client_response_body,",
            "NULL::json AS client_response_body,",
        ),
        (
            "\"usage\".client_response_body_compressed,",
            "CASE WHEN \"usage\".client_response_body_compressed IS NULL THEN NULL ELSE ''::bytea END AS client_response_body_compressed,",
        ),
    ];

    replacements
        .into_iter()
        .fold(sql.to_string(), |current, (from, to)| {
            current.replace(from, to)
        })
}

fn usage_routing_snapshot_from_row(
    row: &sqlx::postgres::PgRow,
) -> Result<UsageRoutingSnapshot, DataLayerError> {
    Ok(UsageRoutingSnapshot {
        candidate_id: row_try_get_optional(row, "routing_candidate_id")?,
        candidate_index: row_try_get_optional::<i32>(row, "routing_candidate_index")?
            .map(|value| to_u64(value, "usage_routing_snapshots.candidate_index"))
            .transpose()?,
        key_name: row_try_get_optional(row, "routing_key_name")?,
        planner_kind: row_try_get_optional(row, "routing_planner_kind")?,
        route_family: row_try_get_optional(row, "routing_route_family")?,
        route_kind: row_try_get_optional(row, "routing_route_kind")?,
        execution_path: row_try_get_optional(row, "routing_execution_path")?,
        local_execution_runtime_miss_reason: row_try_get_optional(
            row,
            "routing_local_execution_runtime_miss_reason",
        )?,
        selected_provider_id: None,
        selected_endpoint_id: None,
        selected_provider_api_key_id: None,
        has_format_conversion: None,
    })
}

fn usage_settlement_pricing_snapshot_from_row(
    row: &sqlx::postgres::PgRow,
) -> Result<UsageSettlementPricingSnapshot, DataLayerError> {
    Ok(UsageSettlementPricingSnapshot {
        billing_status: None,
        billing_snapshot_schema_version: row_try_get_optional(
            row,
            "settlement_billing_snapshot_schema_version",
        )?,
        billing_snapshot_status: row_try_get_optional(row, "settlement_billing_snapshot_status")?,
        settlement_snapshot_schema_version: row_try_get_optional(
            row,
            "settlement_snapshot_schema_version",
        )?,
        settlement_snapshot: row_try_get_optional(row, "settlement_snapshot")?,
        billing_dimensions: row_try_get_optional(row, "settlement_billing_dimensions")?,
        billing_input_tokens: row_try_get_optional(row, "settlement_billing_input_tokens")?,
        billing_effective_input_tokens: row_try_get_optional(
            row,
            "settlement_billing_effective_input_tokens",
        )?,
        billing_output_tokens: row_try_get_optional(row, "settlement_billing_output_tokens")?,
        billing_cache_creation_tokens: row_try_get_optional(
            row,
            "settlement_billing_cache_creation_tokens",
        )?,
        billing_cache_creation_5m_tokens: row_try_get_optional(
            row,
            "settlement_billing_cache_creation_5m_tokens",
        )?,
        billing_cache_creation_1h_tokens: row_try_get_optional(
            row,
            "settlement_billing_cache_creation_1h_tokens",
        )?,
        billing_cache_read_tokens: row_try_get_optional(
            row,
            "settlement_billing_cache_read_tokens",
        )?,
        billing_total_input_context: row_try_get_optional(
            row,
            "settlement_billing_total_input_context",
        )?,
        billing_cache_creation_cost_usd: row_try_get_optional(
            row,
            "settlement_billing_cache_creation_cost_usd",
        )?,
        billing_cache_read_cost_usd: row_try_get_optional(
            row,
            "settlement_billing_cache_read_cost_usd",
        )?,
        billing_total_cost_usd: row_try_get_optional(row, "settlement_billing_total_cost_usd")?,
        billing_actual_total_cost_usd: row_try_get_optional(
            row,
            "settlement_billing_actual_total_cost_usd",
        )?,
        billing_pricing_source: row_try_get_optional(row, "settlement_billing_pricing_source")?,
        billing_rule_id: row_try_get_optional(row, "settlement_billing_rule_id")?,
        billing_rule_version: row_try_get_optional(row, "settlement_billing_rule_version")?,
        rate_multiplier: row_try_get_optional(row, "settlement_rate_multiplier")?,
        is_free_tier: row_try_get_optional(row, "settlement_is_free_tier")?,
        input_price_per_1m: row_try_get_optional(row, "settlement_input_price_per_1m")?,
        output_price_per_1m: row_try_get_optional(row, "settlement_output_price_per_1m")?,
        cache_creation_price_per_1m: row_try_get_optional(
            row,
            "settlement_cache_creation_price_per_1m",
        )?,
        cache_read_price_per_1m: row_try_get_optional(row, "settlement_cache_read_price_per_1m")?,
        price_per_request: row_try_get_optional(row, "settlement_price_per_request")?,
    })
}
