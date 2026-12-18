use super::locking::{find_usage_by_request_id_in_tx, lock_usage_request_id_in_tx};
use super::snapshots::{
    sync_usage_body_blob_storage, sync_usage_http_audit_storage,
    sync_usage_routing_snapshot_storage, sync_usage_settlement_pricing_snapshot_storage,
};
use crate::error::SqlxResultExt;
use crate::usage::counters::outbox::{
    enqueue_api_key_usage_delta_in_tx, enqueue_model_usage_delta_in_tx,
    enqueue_provider_api_key_usage_delta_in_tx,
};
use crate::usage::mapping::bodies::{
    json_bind_text, resolved_write_usage_body_ref, usage_capture_update_allowed,
    UsageHttpAuditHeaders,
};
use crate::usage::mapping::numeric::to_i32;
use crate::usage::mapping::persistence::{
    clear_previous_request_body_facts, prepare_usage_for_persistence,
    project_usage_request_metadata, retain_previous_request_audit_metadata, PreparedUsageUpsert,
};
use crate::usage::preparation::prepare_usage_in_background;
use crate::usage::SqlxUsageReadRepository;
use aether_data_contracts::repository::usage::{
    api_key_usage_contribution, model_usage_contribution, preserve_usage_routing_group_snapshot,
    provider_api_key_usage_contribution, usage_can_recover_terminal_failure,
    usage_lifecycle_update_allowed, ApiKeyUsageDelta, ModelUsageDelta, ProviderApiKeyUsageDelta,
    StoredRequestUsageAudit, UpsertUsageRecord, UsageBodyField,
};
use aether_data_contracts::DataLayerError;
use futures_util::future::BoxFuture;
use serde_json::{Map, Value};
use uuid::Uuid;

pub(in crate::usage) const RESET_STALE_VOID_USAGE_SQL: &str =
    include_str!("../queries/reset_stale_void_usage_sql.sql");
pub(in crate::usage) const RESET_STALE_VOID_USAGE_SETTLEMENT_SNAPSHOT_SQL: &str =
    include_str!("../queries/reset_stale_void_usage_settlement_snapshot_sql.sql");

pub(in crate::usage) const UPSERT_SQL: &str = include_str!("../queries/upsert_sql.sql");

impl SqlxUsageReadRepository {
    pub async fn upsert(
        &self,
        usage: UpsertUsageRecord,
    ) -> Result<StoredRequestUsageAudit, DataLayerError> {
        usage.validate()?;
        // Move the event before cloning or compressing captures, and do not hold a connection
        // while preparing them. Stale lifecycle updates still ignore preparation errors below.
        let (usage, prepared) =
            prepare_usage_in_background(move || Ok(prepare_usage_for_persistence(usage))).await?;
        self.tx_runner
            .run_read_write(|tx| {
                Box::pin(async move {
                    lock_usage_request_id_in_tx(tx, &usage.request_id).await?;

                    let previous_usage =
                        find_usage_by_request_id_in_tx(tx, &usage.request_id).await?;
                    if let Some(previous) = previous_usage.as_ref() {
                        if !usage_lifecycle_update_allowed(
                            &previous.status,
                            &previous.billing_status,
                            previous.updated_at_unix_secs,
                            previous.finalized_at_unix_secs,
                            &usage.status,
                            &usage.billing_status,
                            usage.updated_at_unix_secs,
                            usage.finalized_at_unix_secs,
                        ) {
                            return Ok(previous.clone());
                        }
                    }
                    let recovers_terminal_failure =
                        previous_usage.as_ref().is_some_and(|previous| {
                            usage_can_recover_terminal_failure(
                                &previous.status,
                                &previous.billing_status,
                                &usage.status,
                                &usage.billing_status,
                            )
                        });
                    if recovers_terminal_failure {
                        sqlx::query(RESET_STALE_VOID_USAGE_SQL)
                            .bind(&usage.request_id)
                            .execute(&mut **tx)
                            .await
                            .map_postgres_err()?;
                        sqlx::query(RESET_STALE_VOID_USAGE_SETTLEMENT_SNAPSHOT_SQL)
                            .bind(&usage.request_id)
                            .execute(&mut **tx)
                            .await
                            .map_postgres_err()?;
                    }

                    let PreparedUsageUpsert {
                        request_headers_json,
                        provider_request_headers_json,
                        response_headers_json,
                        client_response_headers_json,
                        request_body_storage,
                        provider_request_body_storage,
                        response_body_storage,
                        client_response_body_storage,
                        http_audit_refs,
                        http_audit_states,
                        http_audit_capture_mode,
                        routing_snapshot,
                        settlement_pricing_snapshot,
                        mut request_metadata_value,
                        mut request_metadata_json,
                        replace_client_request_body_facts,
                        replace_provider_request_body_facts,
                        clear_request_body,
                        clear_provider_request_body,
                        clear_response_body,
                        clear_client_response_body,
                    } = prepared?;
                    let capture_update_allowed = recovers_terminal_failure
                        || usage_capture_update_allowed(
                            previous_usage.as_ref().map(|stored| {
                                (stored.status.as_str(), stored.billing_status.as_str())
                            }),
                            usage.status.as_str(),
                        );
                    let replace_terminal_snapshots =
                        matches!(usage.status.as_str(), "completed" | "failed" | "cancelled");
                    if capture_update_allowed
                        && request_metadata_value.is_none()
                        && (replace_terminal_snapshots
                            || replace_client_request_body_facts
                            || replace_provider_request_body_facts)
                    {
                        let previous_metadata = previous_usage
                            .as_ref()
                            .and_then(|stored| stored.request_metadata.as_ref());
                        let preserve_empty_tombstone = !replace_terminal_snapshots
                            && (replace_client_request_body_facts
                                || replace_provider_request_body_facts);
                        let previous_metadata = if replace_terminal_snapshots {
                            retain_previous_request_audit_metadata(
                                previous_metadata,
                                !replace_client_request_body_facts,
                            )
                        } else {
                            clear_previous_request_body_facts(
                                previous_metadata,
                                replace_client_request_body_facts,
                                replace_provider_request_body_facts,
                            )
                        };
                        request_metadata_value = Some(
                            project_usage_request_metadata(
                                Some(previous_metadata),
                                preserve_empty_tombstone,
                            )
                            .unwrap_or_else(|| Value::Object(Map::new())),
                        );
                        request_metadata_json = json_bind_text(request_metadata_value.as_ref())?;
                    }
                    if capture_update_allowed {
                        request_metadata_value = preserve_usage_routing_group_snapshot(
                            request_metadata_value,
                            previous_usage
                                .as_ref()
                                .and_then(|stored| stored.request_metadata.as_ref()),
                        );
                        request_metadata_json = json_bind_text(request_metadata_value.as_ref())?;
                    }
                    let _row = sqlx::query(UPSERT_SQL)
                        .bind(Uuid::new_v4().to_string())
                        .bind(&usage.request_id)
                        .bind(&usage.user_id)
                        .bind(&usage.api_key_id)
                        .bind(&usage.username)
                        .bind(&usage.api_key_name)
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
                        .bind(usage.is_stream)
                        .bind(usage.input_tokens.map(to_i32).transpose()?)
                        .bind(usage.output_tokens.map(to_i32).transpose()?)
                        .bind(usage.total_tokens.map(to_i32).transpose()?)
                        .bind(usage.cache_creation_input_tokens.map(to_i32).transpose()?)
                        .bind(
                            usage
                                .cache_creation_ephemeral_5m_input_tokens
                                .map(to_i32)
                                .transpose()?,
                        )
                        .bind(
                            usage
                                .cache_creation_ephemeral_1h_input_tokens
                                .map(to_i32)
                                .transpose()?,
                        )
                        .bind(usage.cache_read_input_tokens.map(to_i32).transpose()?)
                        .bind(usage.cache_creation_cost_usd)
                        .bind(usage.cache_read_cost_usd)
                        .bind(None::<f64>)
                        .bind(usage.total_cost_usd)
                        .bind(usage.actual_total_cost_usd)
                        .bind(usage.status_code.map(i32::from))
                        .bind(&usage.error_message)
                        .bind(&usage.error_category)
                        .bind(usage.response_time_ms.map(to_i32).transpose()?)
                        .bind(usage.first_byte_time_ms.map(to_i32).transpose()?)
                        .bind(&usage.status)
                        .bind(&usage.billing_status)
                        .bind(None::<String>)
                        .bind(&request_body_storage.inline_json)
                        .bind(None::<Vec<u8>>)
                        .bind(None::<String>)
                        .bind(&provider_request_body_storage.inline_json)
                        .bind(None::<Vec<u8>>)
                        .bind(None::<String>)
                        .bind(&response_body_storage.inline_json)
                        .bind(None::<Vec<u8>>)
                        .bind(None::<String>)
                        .bind(&client_response_body_storage.inline_json)
                        .bind(None::<Vec<u8>>)
                        .bind(&request_metadata_json)
                        .bind(usage.finalized_at_unix_secs.map(|value| value as f64))
                        .bind(usage.created_at_unix_ms.map(|value| value as f64))
                        .bind(i64::try_from(usage.updated_at_unix_secs).map_err(|_| {
                            DataLayerError::InvalidInput(format!(
                                "usage.updated_at_unix_secs out of range: {}",
                                usage.updated_at_unix_secs
                            ))
                        })?)
                        .bind(request_body_storage.has_detached_blob() || clear_request_body)
                        .bind(
                            provider_request_body_storage.has_detached_blob()
                                || clear_provider_request_body,
                        )
                        .bind(response_body_storage.has_detached_blob() || clear_response_body)
                        .bind(
                            client_response_body_storage.has_detached_blob()
                                || clear_client_response_body,
                        )
                        .bind(capture_update_allowed)
                        .fetch_one(&mut **tx)
                        .await
                        .map_postgres_err()?;
                    if capture_update_allowed {
                        sync_usage_body_blob_storage(
                            &mut **tx,
                            &usage.request_id,
                            UsageBodyField::RequestBody,
                            usage.request_body.as_ref(),
                            &request_body_storage,
                            clear_request_body,
                        )
                        .await?;
                        sync_usage_body_blob_storage(
                            &mut **tx,
                            &usage.request_id,
                            UsageBodyField::ProviderRequestBody,
                            usage.provider_request_body.as_ref(),
                            &provider_request_body_storage,
                            clear_provider_request_body,
                        )
                        .await?;
                        sync_usage_body_blob_storage(
                            &mut **tx,
                            &usage.request_id,
                            UsageBodyField::ResponseBody,
                            usage.response_body.as_ref(),
                            &response_body_storage,
                            clear_response_body,
                        )
                        .await?;
                        sync_usage_body_blob_storage(
                            &mut **tx,
                            &usage.request_id,
                            UsageBodyField::ClientResponseBody,
                            usage.client_response_body.as_ref(),
                            &client_response_body_storage,
                            clear_client_response_body,
                        )
                        .await?;
                        let http_audit_headers = UsageHttpAuditHeaders {
                            request_headers_json: request_headers_json.as_deref(),
                            provider_request_headers_json: provider_request_headers_json.as_deref(),
                            response_headers_json: response_headers_json.as_deref(),
                            client_response_headers_json: client_response_headers_json.as_deref(),
                        };
                        sync_usage_http_audit_storage(
                            &mut **tx,
                            &usage.request_id,
                            &http_audit_headers,
                            &http_audit_refs,
                            &http_audit_states,
                            http_audit_capture_mode,
                        )
                        .await?;
                    }
                    if capture_update_allowed {
                        sync_usage_routing_snapshot_storage(
                            &mut **tx,
                            &usage.request_id,
                            &routing_snapshot,
                            replace_terminal_snapshots,
                        )
                        .await?;
                        sync_usage_settlement_pricing_snapshot_storage(
                            &mut **tx,
                            &usage.request_id,
                            &settlement_pricing_snapshot,
                            replace_terminal_snapshots,
                        )
                        .await?;
                    }

                    let mut stored = find_usage_by_request_id_in_tx(tx, &usage.request_id)
                        .await?
                        .ok_or_else(|| {
                            DataLayerError::UnexpectedValue(format!(
                                "usage row missing after upsert: {}",
                                usage.request_id
                            ))
                        })?;
                    if capture_update_allowed {
                        if request_body_storage.has_detached_blob() {
                            stored.request_body = usage.request_body.clone();
                        }
                        stored.request_headers = usage.request_headers.clone();
                        stored.provider_request_headers = usage.provider_request_headers.clone();
                        if provider_request_body_storage.has_detached_blob() {
                            stored.provider_request_body = usage.provider_request_body.clone();
                        }
                        stored.response_headers = usage.response_headers.clone();
                        if response_body_storage.has_detached_blob() {
                            stored.response_body = usage.response_body.clone();
                        }
                        stored.client_response_headers = usage.client_response_headers.clone();
                        if client_response_body_storage.has_detached_blob() {
                            stored.client_response_body = usage.client_response_body.clone();
                        }
                        stored.request_body_ref = if clear_request_body {
                            None
                        } else {
                            resolved_write_usage_body_ref(
                                usage.request_body_ref.as_deref(),
                                &usage.request_id,
                                UsageBodyField::RequestBody,
                                request_body_storage.has_detached_blob(),
                                http_audit_refs.request_body_ref.as_deref(),
                            )
                        };
                        stored.provider_request_body_ref = if clear_provider_request_body {
                            None
                        } else {
                            resolved_write_usage_body_ref(
                                usage.provider_request_body_ref.as_deref(),
                                &usage.request_id,
                                UsageBodyField::ProviderRequestBody,
                                provider_request_body_storage.has_detached_blob(),
                                http_audit_refs.provider_request_body_ref.as_deref(),
                            )
                        };
                        stored.response_body_ref = if clear_response_body {
                            None
                        } else {
                            resolved_write_usage_body_ref(
                                usage.response_body_ref.as_deref(),
                                &usage.request_id,
                                UsageBodyField::ResponseBody,
                                response_body_storage.has_detached_blob(),
                                http_audit_refs.response_body_ref.as_deref(),
                            )
                        };
                        stored.client_response_body_ref = if clear_client_response_body {
                            None
                        } else {
                            resolved_write_usage_body_ref(
                                usage.client_response_body_ref.as_deref(),
                                &usage.request_id,
                                UsageBodyField::ClientResponseBody,
                                client_response_body_storage.has_detached_blob(),
                                http_audit_refs.client_response_body_ref.as_deref(),
                            )
                        };
                        stored.request_body_state =
                            usage.request_body_state.or(stored.request_body_state);
                        stored.provider_request_body_state = usage
                            .provider_request_body_state
                            .or(stored.provider_request_body_state);
                        stored.response_body_state =
                            usage.response_body_state.or(stored.response_body_state);
                        stored.client_response_body_state = usage
                            .client_response_body_state
                            .or(stored.client_response_body_state);
                        stored.request_metadata = request_metadata_value;
                    }

                    let before_api_key_contribution =
                        previous_usage.as_ref().and_then(api_key_usage_contribution);
                    let after_api_key_contribution = api_key_usage_contribution(&stored);
                    match (
                        before_api_key_contribution.as_ref(),
                        after_api_key_contribution.as_ref(),
                    ) {
                        (Some(before), Some(after)) if before.api_key_id == after.api_key_id => {
                            let delta = ApiKeyUsageDelta::between(before, after);
                            enqueue_api_key_usage_delta_in_tx(
                                tx,
                                &usage.request_id,
                                before.api_key_id.as_str(),
                                &delta,
                            )
                            .await?;
                        }
                        _ => {
                            if let Some(before) = before_api_key_contribution.as_ref() {
                                let delta = ApiKeyUsageDelta::removal(before);
                                enqueue_api_key_usage_delta_in_tx(
                                    tx,
                                    &usage.request_id,
                                    before.api_key_id.as_str(),
                                    &delta,
                                )
                                .await?;
                            }
                            if let Some(after) = after_api_key_contribution.as_ref() {
                                let delta = ApiKeyUsageDelta::addition(after);
                                enqueue_api_key_usage_delta_in_tx(
                                    tx,
                                    &usage.request_id,
                                    after.api_key_id.as_str(),
                                    &delta,
                                )
                                .await?;
                            }
                        }
                    }

                    let before_model_contribution =
                        previous_usage.as_ref().and_then(model_usage_contribution);
                    let after_model_contribution = model_usage_contribution(&stored);
                    match (
                        before_model_contribution.as_ref(),
                        after_model_contribution.as_ref(),
                    ) {
                        (Some(before), Some(after)) if before.model == after.model => {
                            let delta = ModelUsageDelta::between(before, after);
                            enqueue_model_usage_delta_in_tx(
                                tx,
                                &usage.request_id,
                                before.model.as_str(),
                                &delta,
                            )
                            .await?;
                        }
                        _ => {
                            if let Some(before) = before_model_contribution.as_ref() {
                                let delta = ModelUsageDelta::removal(before);
                                enqueue_model_usage_delta_in_tx(
                                    tx,
                                    &usage.request_id,
                                    before.model.as_str(),
                                    &delta,
                                )
                                .await?;
                            }
                            if let Some(after) = after_model_contribution.as_ref() {
                                let delta = ModelUsageDelta::addition(after);
                                enqueue_model_usage_delta_in_tx(
                                    tx,
                                    &usage.request_id,
                                    after.model.as_str(),
                                    &delta,
                                )
                                .await?;
                            }
                        }
                    }

                    let before_provider_contribution = previous_usage
                        .as_ref()
                        .and_then(provider_api_key_usage_contribution);
                    let after_provider_contribution = provider_api_key_usage_contribution(&stored);
                    match (
                        before_provider_contribution.as_ref(),
                        after_provider_contribution.as_ref(),
                    ) {
                        (Some(before), Some(after)) if before.key_id == after.key_id => {
                            let delta = ProviderApiKeyUsageDelta::between(before, after);
                            enqueue_provider_api_key_usage_delta_in_tx(
                                tx,
                                &usage.request_id,
                                before.key_id.as_str(),
                                &delta,
                            )
                            .await?;
                        }
                        _ => {
                            if let Some(before) = before_provider_contribution.as_ref() {
                                let delta = ProviderApiKeyUsageDelta::removal(before);
                                enqueue_provider_api_key_usage_delta_in_tx(
                                    tx,
                                    &usage.request_id,
                                    before.key_id.as_str(),
                                    &delta,
                                )
                                .await?;
                            }
                            if let Some(after) = after_provider_contribution.as_ref() {
                                let delta = ProviderApiKeyUsageDelta::addition(after);
                                enqueue_provider_api_key_usage_delta_in_tx(
                                    tx,
                                    &usage.request_id,
                                    after.key_id.as_str(),
                                    &delta,
                                )
                                .await?;
                            }
                        }
                    }

                    Ok(stored)
                }) as BoxFuture<'_, Result<StoredRequestUsageAudit, DataLayerError>>
            })
            .await
    }
}
