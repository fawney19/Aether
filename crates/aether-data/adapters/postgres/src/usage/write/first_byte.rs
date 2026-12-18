use super::locking::{
    lock_and_find_usage_provider_contributions_in_tx, pending_provider_api_key_contribution,
};
use super::pending::{map_inserted_pending_usage, InsertedPendingUsage};
use crate::error::SqlxResultExt;
use crate::usage::counters::outbox::{
    enqueue_provider_api_key_usage_delta_in_tx, insert_usage_counter_deltas_batch_in_tx,
    prepare_usage_counter_delta_insert, PreparedUsageCounterDeltaInsert, UsageCounterDeltaInsert,
};
use crate::usage::counters::queries::USAGE_COUNTER_KIND_PROVIDER_API_KEY;
use crate::usage::mapping::bodies::json_bind_text;
use crate::usage::mapping::numeric::to_i32;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    sanitize_usage_for_persistence, ProviderApiKeyUsageDelta, UpsertUsageRecord,
};
use aether_data_contracts::DataLayerError;
use sqlx::{Postgres, QueryBuilder};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub(in crate::usage) const UPSERT_FIRST_BYTE_SQL: &str =
    include_str!("../queries/upsert_first_byte_sql.sql");

const UPSERT_FIRST_BYTE_BATCH_PREFIX_SQL: &str = r#"
INSERT INTO "usage" (
  id,
  request_id,
  user_id,
  api_key_id,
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
  status_code,
  response_time_ms,
  first_byte_time_ms,
  status,
  billing_status,
  request_metadata,
  created_at,
  updated_at_unix_secs
)
"#;

#[derive(Debug)]
pub(in crate::usage) struct PreparedFirstByteUsage {
    pub(in crate::usage) usage: UpsertUsageRecord,
    pub(in crate::usage) request_metadata_json: Option<String>,
    pub(in crate::usage) response_time_ms: Option<i32>,
    pub(in crate::usage) first_byte_time_ms: Option<i32>,
    pub(in crate::usage) created_at_unix_ms: Option<f64>,
    pub(in crate::usage) updated_at_unix_secs: i64,
}

pub(in crate::usage) type PartitionedFirstByteUsages =
    (Vec<PreparedFirstByteUsage>, Vec<(usize, UpsertUsageRecord)>);

impl PreparedFirstByteUsage {
    pub(in crate::usage) fn try_from_usage(
        usage: UpsertUsageRecord,
    ) -> Result<Self, DataLayerError> {
        usage.validate()?;
        if usage.status != "streaming" || usage.billing_status != "pending" {
            return Err(DataLayerError::InvalidInput(
                "first-byte usage upsert requires streaming status with pending billing"
                    .to_string(),
            ));
        }

        let usage = sanitize_usage_for_persistence(usage);
        let request_metadata_json = json_bind_text(usage.request_metadata.as_ref())?;
        let response_time_ms = usage.response_time_ms.map(to_i32).transpose()?;
        let first_byte_time_ms = usage.first_byte_time_ms.map(to_i32).transpose()?;
        let created_at_unix_ms = usage.created_at_unix_ms.map(|value| value as f64);
        let updated_at_unix_secs = i64::try_from(usage.updated_at_unix_secs).map_err(|_| {
            DataLayerError::InvalidInput(format!(
                "usage.updated_at_unix_secs out of range: {}",
                usage.updated_at_unix_secs
            ))
        })?;

        Ok(Self {
            usage,
            request_metadata_json,
            response_time_ms,
            first_byte_time_ms,
            created_at_unix_ms,
            updated_at_unix_secs,
        })
    }
}

pub(in crate::usage) fn partition_first_byte_usages(
    usages: Vec<UpsertUsageRecord>,
) -> Result<PartitionedFirstByteUsages, DataLayerError> {
    let mut request_id_counts = BTreeMap::<String, usize>::new();
    for usage in &usages {
        *request_id_counts
            .entry(usage.request_id.clone())
            .or_default() += 1;
    }

    let mut batch_rows = Vec::new();
    let mut fallback_rows = Vec::new();
    for (sequence, usage) in usages.into_iter().enumerate() {
        let original_usage = usage.clone();
        let prepared = PreparedFirstByteUsage::try_from_usage(usage)?;
        if request_id_counts
            .get(&prepared.usage.request_id)
            .copied()
            .unwrap_or_default()
            == 1
        {
            batch_rows.push(prepared);
        } else {
            // Duplicate rows are replayed through the canonical upsert, which owns the
            // persistence sanitizer. Keep the original metadata here so replay semantics remain
            // lossless up to that boundary.
            fallback_rows.push((sequence, original_usage));
        }
    }
    Ok((batch_rows, fallback_rows))
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::usage) struct ProviderApiKeyUsageTransition {
    pub(in crate::usage) request_id: String,
    pub(in crate::usage) key_id: String,
    pub(in crate::usage) delta: ProviderApiKeyUsageDelta,
}

pub(in crate::usage) fn first_byte_provider_contribution_transitions(
    before: Option<&InsertedPendingUsage>,
    after: &InsertedPendingUsage,
) -> Vec<ProviderApiKeyUsageTransition> {
    let request_id = after.request_id.as_str();
    let before_contribution = before.and_then(pending_provider_api_key_contribution);
    let after_contribution = pending_provider_api_key_contribution(after);
    let mut transitions = Vec::with_capacity(2);

    match (before_contribution.as_ref(), after_contribution.as_ref()) {
        (Some(before), Some(after)) if before.key_id == after.key_id => {
            let delta = ProviderApiKeyUsageDelta::between(before, after);
            if !delta.is_noop() {
                transitions.push(ProviderApiKeyUsageTransition {
                    request_id: request_id.to_string(),
                    key_id: after.key_id.clone(),
                    delta,
                });
            }
        }
        _ => {
            if let Some(before) = before_contribution.as_ref() {
                let delta = ProviderApiKeyUsageDelta::removal(before);
                if !delta.is_noop() {
                    transitions.push(ProviderApiKeyUsageTransition {
                        request_id: request_id.to_string(),
                        key_id: before.key_id.clone(),
                        delta,
                    });
                }
            }
            if let Some(after) = after_contribution.as_ref() {
                let delta = ProviderApiKeyUsageDelta::addition(after);
                if !delta.is_noop() {
                    transitions.push(ProviderApiKeyUsageTransition {
                        request_id: request_id.to_string(),
                        key_id: after.key_id.clone(),
                        delta,
                    });
                }
            }
        }
    }
    transitions
}

pub(in crate::usage) fn prepare_first_byte_provider_contribution_transitions(
    before: &BTreeMap<String, InsertedPendingUsage>,
    updated: &[InsertedPendingUsage],
) -> Result<Vec<PreparedUsageCounterDeltaInsert>, DataLayerError> {
    let mut prepared = Vec::with_capacity(updated.len());
    for after in updated {
        for transition in
            first_byte_provider_contribution_transitions(before.get(&after.request_id), after)
        {
            let input = UsageCounterDeltaInsert {
                request_id: &transition.request_id,
                kind: USAGE_COUNTER_KIND_PROVIDER_API_KEY,
                target_id: &transition.key_id,
                target_tunnel_generation: None,
                request_count_delta: transition.delta.request_count,
                total_requests_delta: 0,
                success_count_delta: transition.delta.success_count,
                error_count_delta: transition.delta.error_count,
                dns_failures_delta: 0,
                stream_errors_delta: 0,
                total_tokens_delta: transition.delta.total_tokens,
                total_cost_usd_delta: transition.delta.total_cost_usd,
                total_response_time_ms_delta: transition.delta.total_response_time_ms,
                last_used_at_unix_secs: None,
                last_used_ip: None,
                candidate_last_used_at_unix_secs: transition.delta.candidate_last_used_at_unix_secs,
                removed_last_used_at_unix_secs: transition.delta.removed_last_used_at_unix_secs,
                usage_created_at_unix_secs: transition.delta.usage_created_at_unix_secs,
            };
            if let Some(input) = prepare_usage_counter_delta_insert(input)? {
                prepared.push(input);
            }
        }
    }
    Ok(prepared)
}

pub(in crate::usage) async fn enqueue_first_byte_provider_contribution_transition_in_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    before: Option<&InsertedPendingUsage>,
    after: &InsertedPendingUsage,
) -> Result<(), DataLayerError> {
    for transition in first_byte_provider_contribution_transitions(before, after) {
        enqueue_provider_api_key_usage_delta_in_tx(
            tx,
            &transition.request_id,
            &transition.key_id,
            &transition.delta,
        )
        .await?;
    }
    Ok(())
}

impl SqlxUsageReadRepository {
    pub async fn upsert_first_byte(&self, usage: UpsertUsageRecord) -> Result<(), DataLayerError> {
        usage.validate()?;
        if usage.status != "streaming" || usage.billing_status != "pending" {
            return Err(DataLayerError::InvalidInput(
                "first-byte usage upsert requires streaming status with pending billing"
                    .to_string(),
            ));
        }

        let usage = sanitize_usage_for_persistence(usage);
        let request_metadata_json = json_bind_text(usage.request_metadata.as_ref())?;
        let response_time_ms = usage.response_time_ms.map(to_i32).transpose()?;
        let first_byte_time_ms = usage.first_byte_time_ms.map(to_i32).transpose()?;
        let updated_at_unix_secs = i64::try_from(usage.updated_at_unix_secs).map_err(|_| {
            DataLayerError::InvalidInput(format!(
                "usage.updated_at_unix_secs out of range: {}",
                usage.updated_at_unix_secs
            ))
        })?;

        let mut tx = self.pool.begin().await.map_postgres_err()?;
        let request_ids = vec![usage.request_id.clone()];
        let mut before =
            lock_and_find_usage_provider_contributions_in_tx(&mut tx, &request_ids).await?;
        let before = before.remove(&usage.request_id);
        let stored = sqlx::query(UPSERT_FIRST_BYTE_SQL)
            .bind(Uuid::new_v4().to_string())
            .bind(&usage.request_id)
            .bind(&usage.user_id)
            .bind(&usage.api_key_id)
            .bind(&usage.provider_name)
            .bind(&usage.model)
            .bind(&usage.target_model)
            .bind(&usage.provider_id)
            .bind(&usage.provider_endpoint_id)
            .bind(&usage.provider_api_key_id)
            .bind(&usage.request_type)
            .bind(&usage.api_format)
            .bind(&usage.api_family)
            .bind(&usage.endpoint_kind)
            .bind(&usage.endpoint_api_format)
            .bind(&usage.provider_api_family)
            .bind(&usage.provider_endpoint_kind)
            .bind(usage.has_format_conversion)
            .bind(usage.status_code.map(i32::from))
            .bind(response_time_ms)
            .bind(first_byte_time_ms)
            .bind(&request_metadata_json)
            .bind(usage.created_at_unix_ms.map(|value| value as f64))
            .bind(updated_at_unix_secs)
            .fetch_optional(&mut *tx)
            .await
            .map_postgres_err()?;
        if let Some(stored) = stored {
            let after = map_inserted_pending_usage(stored, "first-byte usage")?;
            enqueue_first_byte_provider_contribution_transition_in_tx(
                &mut tx,
                before.as_ref(),
                &after,
            )
            .await?;
        }
        tx.commit().await.map_postgres_err()?;
        Ok(())
    }

    pub async fn upsert_first_byte_many(
        &self,
        usages: Vec<UpsertUsageRecord>,
    ) -> Result<(), DataLayerError> {
        if usages.is_empty() {
            return Ok(());
        }

        // PostgreSQL rejects a multi-row UPSERT when the same conflict key occurs twice in one
        // statement. Preserve exact single-row merge semantics by replaying duplicate IDs in the
        // caller's input order; the normal unique-ID hot path remains batched.
        let (batch_rows, mut fallback_rows) = partition_first_byte_usages(usages)?;

        if !batch_rows.is_empty() {
            let request_ids = batch_rows
                .iter()
                .map(|row| row.usage.request_id.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            let mut tx = self.pool.begin().await.map_postgres_err()?;
            let before =
                lock_and_find_usage_provider_contributions_in_tx(&mut tx, &request_ids).await?;
            let mut updated = Vec::new();
            for has_format_conversion in [false, true] {
                let matching = batch_rows
                    .iter()
                    .filter(|row| {
                        row.usage.has_format_conversion.is_some() == has_format_conversion
                    })
                    .collect::<Vec<_>>();
                for chunk in matching.chunks(128) {
                    updated.extend(
                        Self::execute_first_byte_batch(&mut tx, chunk, !has_format_conversion)
                            .await?,
                    );
                }
            }
            let counter_deltas =
                prepare_first_byte_provider_contribution_transitions(&before, &updated)?;
            insert_usage_counter_deltas_batch_in_tx(&mut tx, &counter_deltas).await?;
            tx.commit().await.map_postgres_err()?;
        }

        fallback_rows.sort_by_key(|(sequence, _)| *sequence);
        for (_, usage) in fallback_rows {
            self.upsert_first_byte(usage).await?;
        }
        Ok(())
    }

    pub(in crate::usage) async fn execute_first_byte_batch(
        tx: &mut sqlx::Transaction<'_, Postgres>,
        rows: &[&PreparedFirstByteUsage],
        preserve_existing_format_conversion: bool,
    ) -> Result<Vec<InsertedPendingUsage>, DataLayerError> {
        if rows.is_empty() {
            return Ok(Vec::new());
        }

        let mut builder = QueryBuilder::<Postgres>::new(UPSERT_FIRST_BYTE_BATCH_PREFIX_SQL);
        builder.push_values(rows, |mut values, row| {
            values
                .push_bind(Uuid::new_v4().to_string())
                .push_bind(row.usage.request_id.clone())
                .push_bind(row.usage.user_id.clone())
                .push_bind(row.usage.api_key_id.clone())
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
                .push("COALESCE(")
                .push_bind_unseparated(row.usage.has_format_conversion)
                .push_unseparated(", FALSE)")
                .push("TRUE")
                .push("COALESCE(CASE WHEN (CAST(")
                .push_bind_unseparated(row.request_metadata_json.clone())
                .push_unseparated(
                    " AS json)->>'upstream_is_stream') IN ('true', 'false') THEN (CAST(",
                )
                .push_bind_unseparated(row.request_metadata_json.clone())
                .push_unseparated(" AS json)->>'upstream_is_stream')::boolean ELSE NULL END, TRUE)")
                .push_bind(row.usage.status_code.map(i32::from))
                .push_bind(row.response_time_ms)
                .push_bind(row.first_byte_time_ms)
                .push("'streaming'")
                .push("'pending'")
                .push("CAST(")
                .push_bind_unseparated(row.request_metadata_json.clone())
                .push_unseparated(" AS json)")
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
ON CONFLICT (request_id)
DO UPDATE SET
  user_id = COALESCE(EXCLUDED.user_id, "usage".user_id),
  api_key_id = COALESCE(EXCLUDED.api_key_id, "usage".api_key_id),
  provider_name = EXCLUDED.provider_name,
  model = EXCLUDED.model,
  target_model = COALESCE(EXCLUDED.target_model, "usage".target_model),
  provider_id = COALESCE(EXCLUDED.provider_id, "usage".provider_id),
  provider_endpoint_id = COALESCE(EXCLUDED.provider_endpoint_id, "usage".provider_endpoint_id),
  provider_api_key_id = COALESCE(EXCLUDED.provider_api_key_id, "usage".provider_api_key_id),
  request_type = COALESCE(EXCLUDED.request_type, "usage".request_type),
  api_format = COALESCE(EXCLUDED.api_format, "usage".api_format),
  api_family = COALESCE(EXCLUDED.api_family, "usage".api_family),
  endpoint_kind = COALESCE(EXCLUDED.endpoint_kind, "usage".endpoint_kind),
  endpoint_api_format = COALESCE(EXCLUDED.endpoint_api_format, "usage".endpoint_api_format),
  provider_api_family = COALESCE(EXCLUDED.provider_api_family, "usage".provider_api_family),
  provider_endpoint_kind = COALESCE(EXCLUDED.provider_endpoint_kind, "usage".provider_endpoint_kind),
  has_format_conversion =
"#,
        );
        if preserve_existing_format_conversion {
            builder.push("COALESCE(\"usage\".has_format_conversion, FALSE)");
        } else {
            builder.push(
                "COALESCE(EXCLUDED.has_format_conversion, \"usage\".has_format_conversion, FALSE)",
            );
        }
        builder.push(
            r#",
  is_stream = TRUE,
  upstream_is_stream = COALESCE(
    CASE
      WHEN (EXCLUDED.request_metadata->>'upstream_is_stream') IN ('true', 'false')
      THEN (EXCLUDED.request_metadata->>'upstream_is_stream')::boolean
      ELSE NULL
    END,
    "usage".upstream_is_stream,
    "usage".is_stream,
    TRUE
  ),
  status_code = COALESCE(EXCLUDED.status_code, "usage".status_code),
  response_time_ms = CASE
    WHEN EXCLUDED.response_time_ms IS NULL OR EXCLUDED.response_time_ms = 0
      THEN "usage".response_time_ms
    ELSE EXCLUDED.response_time_ms
  END,
  first_byte_time_ms = CASE
    WHEN "usage".first_byte_time_ms IS NOT NULL AND "usage".first_byte_time_ms <> 0
      THEN "usage".first_byte_time_ms
    WHEN EXCLUDED.first_byte_time_ms IS NULL OR EXCLUDED.first_byte_time_ms = 0
      THEN "usage".first_byte_time_ms
    ELSE EXCLUDED.first_byte_time_ms
  END,
  status = 'streaming',
  request_metadata = COALESCE("usage".request_metadata, EXCLUDED.request_metadata),
  updated_at_unix_secs = GREATEST(
    COALESCE(NULLIF("usage".updated_at_unix_secs, 0), 0),
    COALESCE(NULLIF(EXCLUDED.updated_at_unix_secs, 0), 0),
    CAST(EXTRACT(EPOCH FROM "usage".created_at) AS BIGINT)
  )
  WHERE "usage".billing_status = 'pending'
  AND "usage".status IN ('pending', 'streaming')
  AND "usage".finalized_at IS NULL
  AND EXCLUDED.updated_at_unix_secs >= COALESCE(
    NULLIF("usage".updated_at_unix_secs, 0),
    CAST(EXTRACT(EPOCH FROM "usage".created_at) AS BIGINT)
  )
RETURNING
  request_id,
  provider_api_key_id,
  CAST(EXTRACT(EPOCH FROM created_at) AS BIGINT) AS created_at_unix_secs
"#,
        );
        builder
            .build()
            .fetch_all(&mut **tx)
            .await
            .map_postgres_err()?
            .into_iter()
            .map(|row| map_inserted_pending_usage(row, "first-byte usage"))
            .collect()
    }
}
