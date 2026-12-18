use super::locking::lock_usage_request_ids_in_tx;
use crate::error::SqlxResultExt;
use crate::usage::counters::queries::USAGE_COUNTER_KIND_PROVIDER_API_KEY;
use crate::usage::mapping::bodies::usage_body_capture_state_bind_text;
use crate::usage::mapping::numeric::to_i32;
use crate::usage::mapping::persistence::{prepare_usage_for_persistence, PreparedUsageUpsert};
use crate::usage::preparation::prepare_usage_in_background;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{usage_body_ref, UpsertUsageRecord, UsageBodyField};
use aether_data_contracts::DataLayerError;
use sqlx::postgres::PgRow;
use sqlx::{Postgres, QueryBuilder, Row};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

const PENDING_USAGE_BATCH_SIZE: usize = 128;
const INSERT_PENDING_USAGE_BATCH_PREFIX_SQL: &str = r#"
INSERT INTO "usage" (
  id,
  request_id,
  user_id,
  api_key_id,
  username,
  api_key_name,
  provider_name,
  model,
  target_model,
  provider_id,
  provider_endpoint_id,
  provider_api_key_id,
  request_type,
  api_format,
  api_family,
  endpoint_kind,
  endpoint_api_format,
  provider_api_family,
  provider_endpoint_kind,
  has_format_conversion,
  is_stream,
  upstream_is_stream,
  input_tokens,
  output_tokens,
  total_tokens,
  input_output_total_tokens,
  input_context_tokens,
  cache_creation_input_tokens,
  cache_creation_input_tokens_5m,
  cache_creation_input_tokens_1h,
  cache_read_input_tokens,
  cache_creation_cost_usd,
  cache_read_cost_usd,
  output_price_per_1m,
  total_cost_usd,
  actual_total_cost_usd,
  status_code,
  error_message,
  error_category,
  response_time_ms,
  first_byte_time_ms,
  status,
  billing_status,
  request_headers,
  request_body,
  request_body_compressed,
  provider_request_headers,
  provider_request_body,
  provider_request_body_compressed,
  response_headers,
  response_body,
  response_body_compressed,
  client_response_headers,
  client_response_body,
  client_response_body_compressed,
  request_metadata,
  finalized_at,
  created_at,
  updated_at_unix_secs
)
"#;

#[derive(Debug)]
pub(in crate::usage) struct PreparedPendingUsage {
    pub(in crate::usage) usage: UpsertUsageRecord,
    pub(in crate::usage) prepared: PreparedUsageUpsert,
    pub(in crate::usage) input_tokens: i32,
    pub(in crate::usage) output_tokens: i32,
    pub(in crate::usage) total_tokens: i32,
    pub(in crate::usage) input_output_total_tokens: i32,
    pub(in crate::usage) input_context_tokens: i32,
    pub(in crate::usage) cache_creation_input_tokens: i32,
    pub(in crate::usage) cache_creation_ephemeral_5m_input_tokens: i32,
    pub(in crate::usage) cache_creation_ephemeral_1h_input_tokens: i32,
    pub(in crate::usage) cache_read_input_tokens: i32,
    pub(in crate::usage) response_time_ms: Option<i32>,
    pub(in crate::usage) first_byte_time_ms: Option<i32>,
    pub(in crate::usage) routing_candidate_index: Option<i32>,
    pub(in crate::usage) finalized_at_unix_secs: Option<f64>,
    pub(in crate::usage) created_at_unix_ms: Option<f64>,
    pub(in crate::usage) updated_at_unix_secs: i64,
}

#[derive(Debug)]
pub(in crate::usage) struct InsertedPendingUsage {
    pub(in crate::usage) request_id: String,
    pub(in crate::usage) provider_api_key_id: Option<String>,
    pub(in crate::usage) created_at_unix_secs: u64,
}

impl PreparedPendingUsage {
    pub(in crate::usage) fn try_from_usage(
        usage: UpsertUsageRecord,
    ) -> Result<Self, DataLayerError> {
        usage.validate()?;
        if usage.status != "pending" || usage.billing_status != "pending" {
            return Err(DataLayerError::InvalidInput(
                "pending usage batch requires pending status with pending billing".to_string(),
            ));
        }

        // Prepare captures before the accounting sanitizer removes HTTP bodies/headers/states.
        let (usage, prepared) = prepare_usage_for_persistence(usage);
        let prepared = prepared?;
        let input_tokens = usage
            .input_tokens
            .map(to_i32)
            .transpose()?
            .unwrap_or_default();
        let output_tokens = usage
            .output_tokens
            .map(to_i32)
            .transpose()?
            .unwrap_or_default();
        let cache_creation_input_tokens = usage
            .cache_creation_input_tokens
            .map(to_i32)
            .transpose()?
            .unwrap_or_default();
        let cache_creation_ephemeral_5m_input_tokens = usage
            .cache_creation_ephemeral_5m_input_tokens
            .map(to_i32)
            .transpose()?
            .unwrap_or_default();
        let cache_creation_ephemeral_1h_input_tokens = usage
            .cache_creation_ephemeral_1h_input_tokens
            .map(to_i32)
            .transpose()?
            .unwrap_or_default();
        let cache_read_input_tokens = usage
            .cache_read_input_tokens
            .map(to_i32)
            .transpose()?
            .unwrap_or_default();
        let categorized_cache_creation_tokens = checked_pending_usage_sum(&[
            cache_creation_ephemeral_5m_input_tokens,
            cache_creation_ephemeral_1h_input_tokens,
        ])?;
        let effective_cache_creation_tokens = if cache_creation_input_tokens == 0 {
            categorized_cache_creation_tokens
        } else {
            cache_creation_input_tokens
        };
        let input_output_total_tokens = checked_pending_usage_sum(&[input_tokens, output_tokens])?;
        let input_context_tokens = checked_pending_usage_sum(&[
            input_tokens,
            effective_cache_creation_tokens,
            cache_read_input_tokens,
        ])?;
        let total_tokens = match usage.total_tokens {
            Some(value) => to_i32(value)?,
            None => checked_pending_usage_sum(&[
                input_tokens,
                output_tokens,
                effective_cache_creation_tokens,
                cache_read_input_tokens,
            ])?,
        };
        let response_time_ms = usage.response_time_ms.map(to_i32).transpose()?;
        let first_byte_time_ms = usage.first_byte_time_ms.map(to_i32).transpose()?;
        let routing_candidate_index = prepared
            .routing_snapshot
            .candidate_index
            .map(to_i32)
            .transpose()?;
        let finalized_at_unix_secs = usage.finalized_at_unix_secs.map(|value| value as f64);
        let created_at_unix_ms = usage.created_at_unix_ms.map(|value| value as f64);
        let updated_at_unix_secs = i64::try_from(usage.updated_at_unix_secs).map_err(|_| {
            DataLayerError::InvalidInput(format!(
                "usage.updated_at_unix_secs out of range: {}",
                usage.updated_at_unix_secs
            ))
        })?;

        Ok(Self {
            usage,
            prepared,
            input_tokens,
            output_tokens,
            total_tokens,
            input_output_total_tokens,
            input_context_tokens,
            cache_creation_input_tokens,
            cache_creation_ephemeral_5m_input_tokens,
            cache_creation_ephemeral_1h_input_tokens,
            cache_read_input_tokens,
            response_time_ms,
            first_byte_time_ms,
            routing_candidate_index,
            finalized_at_unix_secs,
            created_at_unix_ms,
            updated_at_unix_secs,
        })
    }
}

fn checked_pending_usage_sum(values: &[i32]) -> Result<i32, DataLayerError> {
    let value = values
        .iter()
        .try_fold(0_i64, |total, value| total.checked_add(i64::from(*value)))
        .ok_or_else(|| {
            DataLayerError::UnexpectedValue("pending usage token total overflowed".to_string())
        })?;
    i32::try_from(value).map_err(|_| {
        DataLayerError::UnexpectedValue(format!(
            "pending usage token total exceeds integer range: {value}"
        ))
    })
}

pub(in crate::usage) fn map_inserted_pending_usage(
    row: PgRow,
    context: &str,
) -> Result<InsertedPendingUsage, DataLayerError> {
    let created_at_unix_secs = row
        .try_get::<i64, _>("created_at_unix_secs")
        .map_postgres_err()?;
    Ok(InsertedPendingUsage {
        request_id: row.try_get("request_id").map_postgres_err()?,
        provider_api_key_id: row.try_get("provider_api_key_id").map_postgres_err()?,
        created_at_unix_secs: u64::try_from(created_at_unix_secs).map_err(|_| {
            DataLayerError::UnexpectedValue(format!(
                "{context} created_at is negative: {created_at_unix_secs}"
            ))
        })?,
    })
}

impl SqlxUsageReadRepository {
    pub async fn upsert_pending_many(
        &self,
        usages: Vec<UpsertUsageRecord>,
    ) -> Result<(), DataLayerError> {
        if usages.is_empty() {
            return Ok(());
        }

        let (batch_rows, mut fallback_rows) = prepare_usage_in_background(move || {
            let mut request_id_counts = BTreeMap::<String, usize>::new();
            for usage in &usages {
                *request_id_counts
                    .entry(usage.request_id.clone())
                    .or_default() += 1;
            }

            // Duplicate request IDs must retain the caller's exact sequential merge order.
            let mut batch_rows = Vec::<(usize, PreparedPendingUsage)>::new();
            let mut fallback_rows = Vec::<(usize, UpsertUsageRecord)>::new();
            for (sequence, usage) in usages.into_iter().enumerate() {
                let duplicate = request_id_counts
                    .get(&usage.request_id)
                    .copied()
                    .unwrap_or_default()
                    > 1;
                let original_usage = duplicate.then(|| usage.clone());
                let prepared = PreparedPendingUsage::try_from_usage(usage)?;
                if let Some(original_usage) = original_usage {
                    // Preserve capture markers for the canonical fallback, including validation
                    // of every row before starting the batch transaction.
                    fallback_rows.push((sequence, original_usage));
                } else {
                    batch_rows.push((sequence, prepared));
                }
            }
            Ok((batch_rows, fallback_rows))
        })
        .await?;

        let mut inserted_request_ids = BTreeSet::<String>::new();
        if !batch_rows.is_empty() {
            let mut tx = self.pool.begin().await.map_postgres_err()?;
            let request_ids = batch_rows
                .iter()
                .map(|(_, row)| row.usage.request_id.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            lock_usage_request_ids_in_tx(&mut tx, &request_ids).await?;
            for chunk in batch_rows.chunks(PENDING_USAGE_BATCH_SIZE) {
                let rows = chunk.iter().map(|(_, row)| row).collect::<Vec<_>>();
                let inserted = Self::insert_pending_usage_batch(&mut tx, &rows).await?;
                if inserted.is_empty() {
                    continue;
                }
                let chunk_inserted_ids = inserted
                    .iter()
                    .map(|row| row.request_id.as_str())
                    .collect::<BTreeSet<_>>();
                let inserted_rows = rows
                    .into_iter()
                    .filter(|row| chunk_inserted_ids.contains(row.usage.request_id.as_str()))
                    .collect::<Vec<_>>();

                Self::insert_pending_usage_body_blobs_batch(&mut tx, &inserted_rows).await?;
                Self::insert_pending_usage_http_audits_batch(&mut tx, &inserted_rows).await?;
                Self::insert_pending_usage_routing_snapshots_batch(&mut tx, &inserted_rows).await?;
                Self::insert_pending_usage_settlement_snapshots_batch(&mut tx, &inserted_rows)
                    .await?;
                Self::insert_pending_usage_counter_deltas_batch(&mut tx, &inserted).await?;

                inserted_request_ids.extend(inserted.into_iter().map(|row| row.request_id));
            }
            tx.commit().await.map_postgres_err()?;
        }

        // ON CONFLICT is intentionally DO NOTHING: an existing row can be streaming, terminal, or
        // settled and therefore needs every guard in the canonical upsert transaction. Retrying
        // those rare rows here avoids maintaining a second conflict-merge implementation.
        for (sequence, row) in batch_rows {
            if !inserted_request_ids.contains(&row.usage.request_id) {
                fallback_rows.push((sequence, row.usage));
            }
        }
        fallback_rows.sort_by_key(|(sequence, _)| *sequence);
        for (_, usage) in fallback_rows {
            self.upsert(usage).await?;
        }

        Ok(())
    }

    async fn insert_pending_usage_batch(
        tx: &mut sqlx::Transaction<'_, Postgres>,
        rows: &[&PreparedPendingUsage],
    ) -> Result<Vec<InsertedPendingUsage>, DataLayerError> {
        if rows.is_empty() {
            return Ok(Vec::new());
        }

        let mut builder = QueryBuilder::<Postgres>::new(INSERT_PENDING_USAGE_BATCH_PREFIX_SQL);
        builder.push_values(rows, |mut values, row| {
            values
                .push_bind(Uuid::new_v4().to_string())
                .push_bind(row.usage.request_id.clone())
                .push_bind(row.usage.user_id.clone())
                .push_bind(row.usage.api_key_id.clone())
                .push_bind(None::<String>)
                .push_bind(None::<String>)
                .push_bind(row.usage.provider_name.clone())
                .push_bind(row.usage.model.clone())
                .push_bind(row.usage.target_model.clone())
                .push_bind(row.usage.provider_id.clone())
                .push_bind(row.usage.provider_endpoint_id.clone())
                .push_bind(row.usage.provider_api_key_id.clone())
                .push_bind(row.usage.request_type.clone())
                .push_bind(row.usage.api_format.clone())
                .push_bind(row.usage.api_family.clone())
                .push_bind(row.usage.endpoint_kind.clone())
                .push_bind(row.usage.endpoint_api_format.clone())
                .push_bind(row.usage.provider_api_family.clone())
                .push_bind(row.usage.provider_endpoint_kind.clone())
                .push_bind(row.usage.has_format_conversion.unwrap_or(false))
                .push_bind(row.usage.is_stream.unwrap_or(false))
                .push("COALESCE(CASE WHEN (CAST(")
                .push_bind_unseparated(row.prepared.request_metadata_json.clone())
                .push_unseparated(
                    " AS json)->>'upstream_is_stream') IN ('true', 'false') THEN (CAST(",
                )
                .push_bind_unseparated(row.prepared.request_metadata_json.clone())
                .push_unseparated(" AS json)->>'upstream_is_stream')::boolean ELSE NULL END, ")
                .push_bind_unseparated(row.usage.is_stream.unwrap_or(false))
                .push_unseparated(")")
                .push_bind(row.input_tokens)
                .push_bind(row.output_tokens)
                .push_bind(row.total_tokens)
                .push_bind(row.input_output_total_tokens)
                .push_bind(row.input_context_tokens)
                .push_bind(row.cache_creation_input_tokens)
                .push_bind(row.cache_creation_ephemeral_5m_input_tokens)
                .push_bind(row.cache_creation_ephemeral_1h_input_tokens)
                .push_bind(row.cache_read_input_tokens)
                .push_bind(row.usage.cache_creation_cost_usd.unwrap_or_default())
                .push_bind(row.usage.cache_read_cost_usd)
                .push_bind(0.0_f64)
                .push_bind(row.usage.total_cost_usd.unwrap_or_default())
                .push_bind(row.usage.actual_total_cost_usd)
                .push_bind(row.usage.status_code.map(i32::from))
                .push_bind(row.usage.error_message.clone())
                .push_bind(row.usage.error_category.clone())
                .push_bind(row.response_time_ms)
                .push_bind(row.first_byte_time_ms)
                .push_bind(row.usage.status.clone())
                .push_bind(row.usage.billing_status.clone())
                .push("CAST(NULL AS json)")
                .push("CAST(")
                .push_bind_unseparated(row.prepared.request_body_storage.inline_json.clone())
                .push_unseparated(" AS json)")
                .push_bind(None::<Vec<u8>>)
                .push("CAST(NULL AS json)")
                .push("CAST(")
                .push_bind_unseparated(
                    row.prepared
                        .provider_request_body_storage
                        .inline_json
                        .clone(),
                )
                .push_unseparated(" AS json)")
                .push_bind(None::<Vec<u8>>)
                .push("CAST(NULL AS json)")
                .push("CAST(")
                .push_bind_unseparated(row.prepared.response_body_storage.inline_json.clone())
                .push_unseparated(" AS json)")
                .push_bind(None::<Vec<u8>>)
                .push("CAST(NULL AS json)")
                .push("CAST(")
                .push_bind_unseparated(
                    row.prepared
                        .client_response_body_storage
                        .inline_json
                        .clone(),
                )
                .push_unseparated(" AS json)")
                .push_bind(None::<Vec<u8>>)
                .push("CAST(")
                .push_bind_unseparated(row.prepared.request_metadata_json.clone())
                .push_unseparated(" AS json)")
                .push("CASE WHEN ")
                .push_bind_unseparated(row.finalized_at_unix_secs)
                .push_unseparated("::double precision IS NULL THEN NULL ELSE TO_TIMESTAMP(")
                .push_bind_unseparated(row.finalized_at_unix_secs)
                .push_unseparated("::double precision) END")
                .push("COALESCE(TO_TIMESTAMP(")
                .push_bind_unseparated(row.created_at_unix_ms)
                .push_unseparated("::double precision), NOW())")
                .push("COALESCE(NULLIF(")
                .push_bind_unseparated(row.updated_at_unix_secs)
                .push_unseparated("::bigint, 0), CAST(EXTRACT(EPOCH FROM COALESCE(TO_TIMESTAMP(")
                .push_bind_unseparated(row.created_at_unix_ms)
                .push_unseparated("::double precision), NOW())) AS BIGINT))");
        });
        builder.push(
            r#"
ON CONFLICT (request_id) DO NOTHING
RETURNING
  request_id,
  provider_api_key_id,
  CAST(EXTRACT(EPOCH FROM created_at) AS BIGINT) AS created_at_unix_secs
"#,
        );

        let rows = builder
            .build()
            .fetch_all(&mut **tx)
            .await
            .map_postgres_err()?;
        rows.into_iter()
            .map(|row| {
                let created_at_unix_secs = row
                    .try_get::<i64, _>("created_at_unix_secs")
                    .map_postgres_err()?;
                Ok(InsertedPendingUsage {
                    request_id: row.try_get("request_id").map_postgres_err()?,
                    provider_api_key_id: row.try_get("provider_api_key_id").map_postgres_err()?,
                    created_at_unix_secs: u64::try_from(created_at_unix_secs).map_err(|_| {
                        DataLayerError::UnexpectedValue(format!(
                            "pending usage created_at is negative: {created_at_unix_secs}"
                        ))
                    })?,
                })
            })
            .collect()
    }

    async fn insert_pending_usage_body_blobs_batch(
        tx: &mut sqlx::Transaction<'_, Postgres>,
        rows: &[&PreparedPendingUsage],
    ) -> Result<(), DataLayerError> {
        let mut blobs = Vec::<(String, String, &'static str, Vec<u8>)>::new();
        for row in rows {
            for (field, storage) in [
                (
                    UsageBodyField::RequestBody,
                    &row.prepared.request_body_storage,
                ),
                (
                    UsageBodyField::ProviderRequestBody,
                    &row.prepared.provider_request_body_storage,
                ),
                (
                    UsageBodyField::ResponseBody,
                    &row.prepared.response_body_storage,
                ),
                (
                    UsageBodyField::ClientResponseBody,
                    &row.prepared.client_response_body_storage,
                ),
            ] {
                if let Some(payload) = storage.detached_blob_bytes.as_ref() {
                    blobs.push((
                        usage_body_ref(&row.usage.request_id, field),
                        row.usage.request_id.clone(),
                        field.as_storage_field(),
                        payload.clone(),
                    ));
                }
            }
        }
        if blobs.is_empty() {
            return Ok(());
        }

        let mut builder = QueryBuilder::<Postgres>::new(
            "INSERT INTO usage_body_blobs (body_ref, request_id, body_field, payload_gzip) ",
        );
        builder.push_values(&blobs, |mut values, row| {
            values
                .push_bind(row.0.clone())
                .push_bind(row.1.clone())
                .push_bind(row.2)
                .push_bind(row.3.clone());
        });
        builder.push(
            " ON CONFLICT (body_ref) DO UPDATE SET payload_gzip = EXCLUDED.payload_gzip, updated_at = NOW()",
        );
        builder
            .build()
            .execute(&mut **tx)
            .await
            .map_postgres_err()?;
        Ok(())
    }

    async fn insert_pending_usage_http_audits_batch(
        tx: &mut sqlx::Transaction<'_, Postgres>,
        rows: &[&PreparedPendingUsage],
    ) -> Result<(), DataLayerError> {
        let rows = rows
            .iter()
            .copied()
            .filter(|row| {
                row.prepared.request_headers_json.is_some()
                    || row.prepared.provider_request_headers_json.is_some()
                    || row.prepared.response_headers_json.is_some()
                    || row.prepared.client_response_headers_json.is_some()
                    || row.prepared.http_audit_refs.any_present()
                    || row.prepared.http_audit_states.any_present()
                    || row.prepared.http_audit_capture_mode != "none"
            })
            .collect::<Vec<_>>();
        if rows.is_empty() {
            return Ok(());
        }

        let mut builder = QueryBuilder::<Postgres>::new(
            r#"INSERT INTO usage_http_audits (
request_id, request_headers, provider_request_headers, response_headers,
client_response_headers, request_body_ref, provider_request_body_ref,
response_body_ref, client_response_body_ref, request_body_state,
provider_request_body_state, response_body_state, client_response_body_state,
body_capture_mode
) "#,
        );
        builder.push_values(&rows, |mut values, row| {
            values
                .push_bind(row.usage.request_id.clone())
                .push("CAST(")
                .push_bind_unseparated(row.prepared.request_headers_json.clone())
                .push_unseparated(" AS json)")
                .push("CAST(")
                .push_bind_unseparated(row.prepared.provider_request_headers_json.clone())
                .push_unseparated(" AS json)")
                .push("CAST(")
                .push_bind_unseparated(row.prepared.response_headers_json.clone())
                .push_unseparated(" AS json)")
                .push("CAST(")
                .push_bind_unseparated(row.prepared.client_response_headers_json.clone())
                .push_unseparated(" AS json)")
                .push_bind(row.prepared.http_audit_refs.request_body_ref.clone())
                .push_bind(
                    row.prepared
                        .http_audit_refs
                        .provider_request_body_ref
                        .clone(),
                )
                .push_bind(row.prepared.http_audit_refs.response_body_ref.clone())
                .push_bind(
                    row.prepared
                        .http_audit_refs
                        .client_response_body_ref
                        .clone(),
                )
                .push_bind(usage_body_capture_state_bind_text(
                    row.prepared.http_audit_states.request_body_state,
                ))
                .push_bind(usage_body_capture_state_bind_text(
                    row.prepared.http_audit_states.provider_request_body_state,
                ))
                .push_bind(usage_body_capture_state_bind_text(
                    row.prepared.http_audit_states.response_body_state,
                ))
                .push_bind(usage_body_capture_state_bind_text(
                    row.prepared.http_audit_states.client_response_body_state,
                ))
                .push_bind(row.prepared.http_audit_capture_mode);
        });
        builder.push(
            r#"
ON CONFLICT (request_id) DO UPDATE SET
  request_headers = COALESCE(EXCLUDED.request_headers, usage_http_audits.request_headers),
  provider_request_headers = COALESCE(EXCLUDED.provider_request_headers, usage_http_audits.provider_request_headers),
  response_headers = COALESCE(EXCLUDED.response_headers, usage_http_audits.response_headers),
  client_response_headers = COALESCE(EXCLUDED.client_response_headers, usage_http_audits.client_response_headers),
  request_body_ref = CASE WHEN EXCLUDED.request_body_state = 'none' THEN NULL ELSE COALESCE(EXCLUDED.request_body_ref, usage_http_audits.request_body_ref) END,
  provider_request_body_ref = CASE WHEN EXCLUDED.provider_request_body_state = 'none' THEN NULL ELSE COALESCE(EXCLUDED.provider_request_body_ref, usage_http_audits.provider_request_body_ref) END,
  response_body_ref = CASE WHEN EXCLUDED.response_body_state = 'none' THEN NULL ELSE COALESCE(EXCLUDED.response_body_ref, usage_http_audits.response_body_ref) END,
  client_response_body_ref = CASE WHEN EXCLUDED.client_response_body_state = 'none' THEN NULL ELSE COALESCE(EXCLUDED.client_response_body_ref, usage_http_audits.client_response_body_ref) END,
  request_body_state = COALESCE(EXCLUDED.request_body_state, usage_http_audits.request_body_state),
  provider_request_body_state = COALESCE(EXCLUDED.provider_request_body_state, usage_http_audits.provider_request_body_state),
  response_body_state = COALESCE(EXCLUDED.response_body_state, usage_http_audits.response_body_state),
  client_response_body_state = COALESCE(EXCLUDED.client_response_body_state, usage_http_audits.client_response_body_state),
  body_capture_mode = CASE
    WHEN EXCLUDED.body_capture_mode = 'none' AND (
      EXCLUDED.request_body_state = 'none' OR EXCLUDED.provider_request_body_state = 'none'
      OR EXCLUDED.response_body_state = 'none' OR EXCLUDED.client_response_body_state = 'none'
    ) THEN 'none'
    ELSE COALESCE(NULLIF(EXCLUDED.body_capture_mode, 'none'), usage_http_audits.body_capture_mode, 'none')
  END,
  updated_at = NOW()
"#,
        );
        builder
            .build()
            .execute(&mut **tx)
            .await
            .map_postgres_err()?;
        Ok(())
    }

    async fn insert_pending_usage_routing_snapshots_batch(
        tx: &mut sqlx::Transaction<'_, Postgres>,
        rows: &[&PreparedPendingUsage],
    ) -> Result<(), DataLayerError> {
        let rows = rows
            .iter()
            .copied()
            .filter(|row| row.prepared.routing_snapshot.any_present())
            .collect::<Vec<_>>();
        if rows.is_empty() {
            return Ok(());
        }

        let mut builder = QueryBuilder::<Postgres>::new(
            r#"INSERT INTO usage_routing_snapshots (
request_id, candidate_id, candidate_index, key_name, planner_kind, route_family,
route_kind, execution_path, local_execution_runtime_miss_reason,
selected_provider_id, selected_endpoint_id, selected_provider_api_key_id,
has_format_conversion
) "#,
        );
        builder.push_values(&rows, |mut values, row| {
            let snapshot = &row.prepared.routing_snapshot;
            values
                .push_bind(row.usage.request_id.clone())
                .push_bind(snapshot.candidate_id.clone())
                .push_bind(row.routing_candidate_index)
                .push_bind(snapshot.key_name.clone())
                .push_bind(snapshot.planner_kind.clone())
                .push_bind(snapshot.route_family.clone())
                .push_bind(snapshot.route_kind.clone())
                .push_bind(snapshot.execution_path.clone())
                .push_bind(snapshot.local_execution_runtime_miss_reason.clone())
                .push_bind(snapshot.selected_provider_id.clone())
                .push_bind(snapshot.selected_endpoint_id.clone())
                .push_bind(snapshot.selected_provider_api_key_id.clone())
                .push_bind(snapshot.has_format_conversion);
        });
        builder.push(
            r#"
ON CONFLICT (request_id) DO UPDATE SET
  candidate_id = COALESCE(EXCLUDED.candidate_id, usage_routing_snapshots.candidate_id),
  candidate_index = COALESCE(EXCLUDED.candidate_index, usage_routing_snapshots.candidate_index),
  key_name = COALESCE(EXCLUDED.key_name, usage_routing_snapshots.key_name),
  planner_kind = COALESCE(EXCLUDED.planner_kind, usage_routing_snapshots.planner_kind),
  route_family = COALESCE(EXCLUDED.route_family, usage_routing_snapshots.route_family),
  route_kind = COALESCE(EXCLUDED.route_kind, usage_routing_snapshots.route_kind),
  execution_path = COALESCE(EXCLUDED.execution_path, usage_routing_snapshots.execution_path),
  local_execution_runtime_miss_reason = COALESCE(EXCLUDED.local_execution_runtime_miss_reason, usage_routing_snapshots.local_execution_runtime_miss_reason),
  selected_provider_id = COALESCE(EXCLUDED.selected_provider_id, usage_routing_snapshots.selected_provider_id),
  selected_endpoint_id = COALESCE(EXCLUDED.selected_endpoint_id, usage_routing_snapshots.selected_endpoint_id),
  selected_provider_api_key_id = COALESCE(EXCLUDED.selected_provider_api_key_id, usage_routing_snapshots.selected_provider_api_key_id),
  has_format_conversion = COALESCE(EXCLUDED.has_format_conversion, usage_routing_snapshots.has_format_conversion),
  updated_at = NOW()
"#,
        );
        builder
            .build()
            .execute(&mut **tx)
            .await
            .map_postgres_err()?;
        Ok(())
    }

    async fn insert_pending_usage_settlement_snapshots_batch(
        tx: &mut sqlx::Transaction<'_, Postgres>,
        rows: &[&PreparedPendingUsage],
    ) -> Result<(), DataLayerError> {
        let rows = rows
            .iter()
            .copied()
            .filter(|row| row.prepared.settlement_pricing_snapshot.any_present())
            .collect::<Vec<_>>();
        if rows.is_empty() {
            return Ok(());
        }

        let mut builder = QueryBuilder::<Postgres>::new(
            r#"INSERT INTO usage_settlement_snapshots (
request_id, billing_status, billing_snapshot_schema_version, billing_snapshot_status,
settlement_snapshot_schema_version, settlement_snapshot, billing_dimensions,
billing_input_tokens, billing_effective_input_tokens, billing_output_tokens,
billing_cache_creation_tokens, billing_cache_creation_5m_tokens,
billing_cache_creation_1h_tokens, billing_cache_read_tokens,
billing_total_input_context, billing_cache_creation_cost_usd,
billing_cache_read_cost_usd, billing_total_cost_usd, billing_actual_total_cost_usd,
billing_pricing_source, billing_rule_id, billing_rule_version, rate_multiplier,
is_free_tier, input_price_per_1m, output_price_per_1m,
cache_creation_price_per_1m, cache_read_price_per_1m, price_per_request
) "#,
        );
        builder.push_values(&rows, |mut values, row| {
            let snapshot = &row.prepared.settlement_pricing_snapshot;
            values
                .push_bind(row.usage.request_id.clone())
                .push_bind(
                    snapshot
                        .billing_status
                        .clone()
                        .unwrap_or_else(|| "pending".to_string()),
                )
                .push_bind(snapshot.billing_snapshot_schema_version.clone())
                .push_bind(snapshot.billing_snapshot_status.clone())
                .push_bind(snapshot.settlement_snapshot_schema_version.clone())
                .push_bind(snapshot.settlement_snapshot.clone())
                .push_bind(snapshot.billing_dimensions.clone())
                .push_bind(snapshot.billing_input_tokens)
                .push_bind(snapshot.billing_effective_input_tokens)
                .push_bind(snapshot.billing_output_tokens)
                .push_bind(snapshot.billing_cache_creation_tokens)
                .push_bind(snapshot.billing_cache_creation_5m_tokens)
                .push_bind(snapshot.billing_cache_creation_1h_tokens)
                .push_bind(snapshot.billing_cache_read_tokens)
                .push_bind(snapshot.billing_total_input_context)
                .push_bind(snapshot.billing_cache_creation_cost_usd)
                .push_bind(snapshot.billing_cache_read_cost_usd)
                .push_bind(snapshot.billing_total_cost_usd)
                .push_bind(snapshot.billing_actual_total_cost_usd)
                .push_bind(snapshot.billing_pricing_source.clone())
                .push_bind(snapshot.billing_rule_id.clone())
                .push_bind(snapshot.billing_rule_version.clone())
                .push_bind(snapshot.rate_multiplier)
                .push_bind(snapshot.is_free_tier)
                .push_bind(snapshot.input_price_per_1m)
                .push_bind(snapshot.output_price_per_1m)
                .push_bind(snapshot.cache_creation_price_per_1m)
                .push_bind(snapshot.cache_read_price_per_1m)
                .push_bind(snapshot.price_per_request);
        });
        builder.push(
            r#"
ON CONFLICT (request_id) DO UPDATE SET
  billing_status = usage_settlement_snapshots.billing_status,
  billing_snapshot_schema_version = COALESCE(EXCLUDED.billing_snapshot_schema_version, usage_settlement_snapshots.billing_snapshot_schema_version),
  billing_snapshot_status = COALESCE(EXCLUDED.billing_snapshot_status, usage_settlement_snapshots.billing_snapshot_status),
  settlement_snapshot_schema_version = COALESCE(EXCLUDED.settlement_snapshot_schema_version, usage_settlement_snapshots.settlement_snapshot_schema_version),
  settlement_snapshot = COALESCE(EXCLUDED.settlement_snapshot, usage_settlement_snapshots.settlement_snapshot),
  billing_dimensions = COALESCE(EXCLUDED.billing_dimensions, usage_settlement_snapshots.billing_dimensions),
  billing_input_tokens = COALESCE(EXCLUDED.billing_input_tokens, usage_settlement_snapshots.billing_input_tokens),
  billing_effective_input_tokens = COALESCE(EXCLUDED.billing_effective_input_tokens, usage_settlement_snapshots.billing_effective_input_tokens),
  billing_output_tokens = COALESCE(EXCLUDED.billing_output_tokens, usage_settlement_snapshots.billing_output_tokens),
  billing_cache_creation_tokens = COALESCE(EXCLUDED.billing_cache_creation_tokens, usage_settlement_snapshots.billing_cache_creation_tokens),
  billing_cache_creation_5m_tokens = COALESCE(EXCLUDED.billing_cache_creation_5m_tokens, usage_settlement_snapshots.billing_cache_creation_5m_tokens),
  billing_cache_creation_1h_tokens = COALESCE(EXCLUDED.billing_cache_creation_1h_tokens, usage_settlement_snapshots.billing_cache_creation_1h_tokens),
  billing_cache_read_tokens = COALESCE(EXCLUDED.billing_cache_read_tokens, usage_settlement_snapshots.billing_cache_read_tokens),
  billing_total_input_context = COALESCE(EXCLUDED.billing_total_input_context, usage_settlement_snapshots.billing_total_input_context),
  billing_cache_creation_cost_usd = COALESCE(EXCLUDED.billing_cache_creation_cost_usd, usage_settlement_snapshots.billing_cache_creation_cost_usd),
  billing_cache_read_cost_usd = COALESCE(EXCLUDED.billing_cache_read_cost_usd, usage_settlement_snapshots.billing_cache_read_cost_usd),
  billing_total_cost_usd = COALESCE(EXCLUDED.billing_total_cost_usd, usage_settlement_snapshots.billing_total_cost_usd),
  billing_actual_total_cost_usd = COALESCE(EXCLUDED.billing_actual_total_cost_usd, usage_settlement_snapshots.billing_actual_total_cost_usd),
  billing_pricing_source = COALESCE(EXCLUDED.billing_pricing_source, usage_settlement_snapshots.billing_pricing_source),
  billing_rule_id = COALESCE(EXCLUDED.billing_rule_id, usage_settlement_snapshots.billing_rule_id),
  billing_rule_version = COALESCE(EXCLUDED.billing_rule_version, usage_settlement_snapshots.billing_rule_version),
  rate_multiplier = COALESCE(EXCLUDED.rate_multiplier, usage_settlement_snapshots.rate_multiplier),
  is_free_tier = COALESCE(EXCLUDED.is_free_tier, usage_settlement_snapshots.is_free_tier),
  input_price_per_1m = COALESCE(EXCLUDED.input_price_per_1m, usage_settlement_snapshots.input_price_per_1m),
  output_price_per_1m = COALESCE(EXCLUDED.output_price_per_1m, usage_settlement_snapshots.output_price_per_1m),
  cache_creation_price_per_1m = COALESCE(EXCLUDED.cache_creation_price_per_1m, usage_settlement_snapshots.cache_creation_price_per_1m),
  cache_read_price_per_1m = COALESCE(EXCLUDED.cache_read_price_per_1m, usage_settlement_snapshots.cache_read_price_per_1m),
  price_per_request = COALESCE(EXCLUDED.price_per_request, usage_settlement_snapshots.price_per_request),
  updated_at = NOW()
"#,
        );
        builder
            .build()
            .execute(&mut **tx)
            .await
            .map_postgres_err()?;
        Ok(())
    }

    async fn insert_pending_usage_counter_deltas_batch(
        tx: &mut sqlx::Transaction<'_, Postgres>,
        rows: &[InsertedPendingUsage],
    ) -> Result<(), DataLayerError> {
        let rows = rows
            .iter()
            .filter(|row| {
                row.provider_api_key_id
                    .as_deref()
                    .is_some_and(|value| !value.trim().is_empty())
            })
            .collect::<Vec<_>>();
        if rows.is_empty() {
            return Ok(());
        }

        let mut builder = QueryBuilder::<Postgres>::new(
            r#"INSERT INTO usage_counter_deltas (
id, request_id, kind, target_id, request_count_delta, total_requests_delta,
success_count_delta, error_count_delta, dns_failures_delta, stream_errors_delta,
total_tokens_delta, total_cost_usd_delta, total_response_time_ms_delta,
last_used_at_unix_secs, last_used_ip, candidate_last_used_at_unix_secs,
removed_last_used_at_unix_secs, usage_created_at_unix_secs
) "#,
        );
        builder.push_values(&rows, |mut values, row| {
            let created_at_unix_secs = i64::try_from(row.created_at_unix_secs).unwrap_or(i64::MAX);
            values
                .push_bind(Uuid::new_v4().to_string())
                .push_bind(row.request_id.clone())
                .push_bind(USAGE_COUNTER_KIND_PROVIDER_API_KEY)
                .push_bind(
                    row.provider_api_key_id
                        .as_deref()
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                )
                .push_bind(1_i64)
                .push_bind(0_i64)
                .push_bind(0_i64)
                .push_bind(0_i64)
                .push_bind(0_i64)
                .push_bind(0_i64)
                .push_bind(0_i64)
                .push_bind(0.0_f64)
                .push_bind(0_i64)
                .push_bind(None::<i64>)
                .push_bind(None::<String>)
                .push_bind(Some(created_at_unix_secs))
                .push_bind(None::<i64>)
                .push_bind(Some(created_at_unix_secs));
        });
        builder
            .build()
            .execute(&mut **tx)
            .await
            .map_postgres_err()?;
        Ok(())
    }
}
