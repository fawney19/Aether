use aether_billing::enrich_usage_event_with_billing;
use aether_billing::BillingModelContextLookup;
use aether_data_contracts::repository::billing::StoredBillingModelContext;
use aether_data_contracts::repository::candidate_selection::StoredMinimalCandidateSelectionRow;
use aether_data_contracts::repository::candidates::DecisionTrace;
use aether_data_contracts::repository::provider_catalog::{
    StoredProviderCatalogEndpoint, StoredProviderCatalogKey, StoredProviderCatalogProvider,
};
use aether_data_contracts::repository::proxy_nodes::ProxyNodeTrafficMutation;
use aether_data_contracts::repository::settlement::{
    ReconcileUsagePolicyCostInput, StoredUsagePolicyCostReservation, StoredUsageSettlement,
    UsageSettlementInput,
};
use aether_data_contracts::repository::usage::{
    ProxyNodeCounterDelta, StoredRequestUsageAudit, UpsertUsageRecord, UsageWriteRepository,
};
use aether_data_contracts::repository::video_tasks::{StoredVideoTask, VideoTaskLookupKey};
use aether_data_runtime::repository::audit::RequestAuditReader;
use aether_data_runtime::repository::auth::{
    AuthApiKeyLookupKey, ResolvedAuthApiKeySnapshotReader, StoredAuthApiKeySnapshot,
};
use aether_data_runtime::DataLayerError;
use aether_runtime_state::RuntimeQueueStore;
use aether_usage_runtime::{
    UsageBillingEventEnricher, UsageBodyCapturePolicy, UsageEvent, UsageRecordWriter,
    UsageRequestRecordLevel, UsageRuntimeAccess, UsageSettlementWriter,
};
use aether_video_tasks::StoredVideoTaskReadSide;
use async_trait::async_trait;
use serde_json::Value;

use super::GatewayDataState;
use crate::data::candidate_selection::MinimalCandidateSelectionRowSource;
use crate::provider_transport::ProviderTransportSnapshotSource;

const REQUEST_RECORD_LEVEL_KEY: &str = "request_record_level";
const LEGACY_REQUEST_LOG_LEVEL_KEY: &str = "request_log_level";
const REQUEST_RECORD_COMPACT_BASE64_IMAGES_KEY: &str = "request_record_compact_base64_images";
const REQUEST_RECORD_MAX_BODY_SIZE_KB_KEY: &str = "request_record_max_body_size_kb";

fn usage_request_record_level_from_value(value: Option<&Value>) -> UsageRequestRecordLevel {
    let Some(value) = value.and_then(Value::as_str).map(str::trim) else {
        return UsageRequestRecordLevel::Basic;
    };

    if value.eq_ignore_ascii_case("full") {
        UsageRequestRecordLevel::Full
    } else {
        UsageRequestRecordLevel::Basic
    }
}

fn usage_body_capture_limit_bytes_from_value(value: Option<&Value>) -> Option<usize> {
    value
        .and_then(Value::as_u64)
        .filter(|kilobytes| *kilobytes > 0)
        .and_then(|kilobytes| kilobytes.checked_mul(1024))
        .and_then(|bytes| usize::try_from(bytes).ok())
}

#[async_trait]
impl RequestAuditReader for GatewayDataState {
    async fn find_request_usage_audit_by_request_id(
        &self,
        request_id: &str,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        GatewayDataState::find_request_usage_by_request_id(self, request_id).await
    }

    async fn read_request_decision_trace(
        &self,
        request_id: &str,
        attempted_only: bool,
    ) -> Result<Option<DecisionTrace>, DataLayerError> {
        GatewayDataState::read_decision_trace(self, request_id, attempted_only).await
    }

    async fn read_resolved_auth_api_key_snapshot(
        &self,
        user_id: &str,
        api_key_id: &str,
        now_unix_secs: u64,
    ) -> Result<
        Option<aether_data_runtime::repository::auth::ResolvedAuthApiKeySnapshot>,
        DataLayerError,
    > {
        GatewayDataState::read_auth_api_key_snapshot(self, user_id, api_key_id, now_unix_secs).await
    }
}

#[async_trait]
impl ResolvedAuthApiKeySnapshotReader for GatewayDataState {
    async fn find_stored_auth_api_key_snapshot(
        &self,
        key: AuthApiKeyLookupKey<'_>,
    ) -> Result<Option<StoredAuthApiKeySnapshot>, DataLayerError> {
        GatewayDataState::find_auth_api_key_snapshot(self, key).await
    }
}

#[async_trait]
impl StoredVideoTaskReadSide for GatewayDataState {
    async fn find_stored_video_task(
        &self,
        key: VideoTaskLookupKey<'_>,
    ) -> Result<Option<StoredVideoTask>, DataLayerError> {
        GatewayDataState::find_video_task(self, key).await
    }

    async fn find_stored_video_task_for_user(
        &self,
        key: VideoTaskLookupKey<'_>,
        user_id: &str,
    ) -> Result<Option<StoredVideoTask>, DataLayerError> {
        GatewayDataState::find_video_task_for_user(self, key, user_id).await
    }
}

#[async_trait]
impl ProviderTransportSnapshotSource for GatewayDataState {
    fn encryption_key(&self) -> Option<&str> {
        GatewayDataState::encryption_key(self)
    }

    async fn list_provider_catalog_providers_by_ids(
        &self,
        ids: &[String],
    ) -> Result<Vec<StoredProviderCatalogProvider>, DataLayerError> {
        GatewayDataState::list_provider_catalog_providers_by_ids(self, ids).await
    }

    async fn list_provider_catalog_endpoints_by_ids(
        &self,
        ids: &[String],
    ) -> Result<Vec<StoredProviderCatalogEndpoint>, DataLayerError> {
        GatewayDataState::list_provider_catalog_endpoints_by_ids(self, ids).await
    }

    async fn list_provider_catalog_keys_by_ids(
        &self,
        ids: &[String],
    ) -> Result<Vec<StoredProviderCatalogKey>, DataLayerError> {
        GatewayDataState::list_provider_catalog_keys_by_ids(self, ids).await
    }
}

#[async_trait]
impl MinimalCandidateSelectionRowSource for GatewayDataState {
    async fn read_minimal_candidate_selection_rows_for_api_format_and_global_model(
        &self,
        api_format: &str,
        global_model_name: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.list_minimal_candidate_selection_rows(api_format, global_model_name)
            .await
    }

    async fn read_minimal_candidate_selection_rows_for_api_format_and_requested_model(
        &self,
        api_format: &str,
        requested_model_name: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.list_minimal_candidate_selection_rows_for_requested_model(
            api_format,
            requested_model_name,
        )
        .await
    }

    async fn read_minimal_candidate_selection_rows_for_api_format_and_requested_model_page(
        &self,
        query: &aether_data_contracts::repository::candidate_selection::StoredRequestedModelCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.list_minimal_candidate_selection_rows_for_requested_model_page(query)
            .await
    }

    async fn read_minimal_candidate_selection_rows_for_api_format(
        &self,
        api_format: &str,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.list_minimal_candidate_selection_rows_for_api_format(api_format)
            .await
    }

    async fn read_minimal_candidate_selection_rows_for_api_format_page(
        &self,
        query: &aether_data_contracts::repository::candidate_selection::StoredApiFormatCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.list_minimal_candidate_selection_rows_for_api_format_page(query)
            .await
    }

    async fn read_pool_key_candidate_rows_for_group(
        &self,
        query: &aether_data_contracts::repository::candidate_selection::StoredPoolKeyCandidateRowsQuery,
    ) -> Result<Vec<StoredMinimalCandidateSelectionRow>, DataLayerError> {
        self.list_pool_key_candidate_rows_for_group(query).await
    }

    async fn read_reserved_global_model_name(
        &self,
        model_name: &str,
    ) -> Result<Option<String>, DataLayerError> {
        Ok(self
            .get_public_global_model_by_name(model_name)
            .await?
            .map(|global_model| global_model.name))
    }
}

#[async_trait]
impl BillingModelContextLookup for GatewayDataState {
    async fn find_billing_model_context_by_model_id(
        &self,
        provider_id: &str,
        provider_api_key_id: Option<&str>,
        model_id: &str,
    ) -> Result<Option<StoredBillingModelContext>, DataLayerError> {
        GatewayDataState::find_billing_model_context_by_model_id(
            self,
            provider_id,
            provider_api_key_id,
            model_id,
        )
        .await
    }

    async fn find_billing_model_context(
        &self,
        provider_id: &str,
        provider_api_key_id: Option<&str>,
        global_model_name: &str,
    ) -> Result<Option<StoredBillingModelContext>, DataLayerError> {
        GatewayDataState::find_billing_model_context(
            self,
            provider_id,
            provider_api_key_id,
            global_model_name,
        )
        .await
    }
}

#[async_trait]
impl UsageSettlementWriter for GatewayDataState {
    fn has_usage_settlement_writer(&self) -> bool {
        GatewayDataState::has_settlement_writer(self)
    }

    async fn reconcile_usage_policy_cost(
        &self,
        input: ReconcileUsagePolicyCostInput,
    ) -> Result<Option<StoredUsagePolicyCostReservation>, DataLayerError> {
        GatewayDataState::reconcile_usage_policy_cost(self, input).await
    }

    async fn settle_usage(
        &self,
        input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        GatewayDataState::settle_usage(self, input).await
    }
}

#[async_trait]
impl UsageBillingEventEnricher for GatewayDataState {
    async fn enrich_usage_event(&self, event: &mut UsageEvent) -> Result<(), DataLayerError> {
        enrich_usage_event_with_billing(self, event).await
    }
}

#[async_trait]
impl UsageRuntimeAccess for GatewayDataState {
    fn has_usage_writer(&self) -> bool {
        GatewayDataState::has_usage_writer(self)
    }

    fn has_usage_worker_queue(&self) -> bool {
        GatewayDataState::has_usage_worker_queue(self)
    }

    fn usage_worker_queue(&self) -> Option<std::sync::Arc<dyn RuntimeQueueStore>> {
        GatewayDataState::usage_worker_queue(self)
    }

    fn supports_first_byte_usage_fast_path(&self) -> bool {
        self.usage_writer
            .as_ref()
            .is_some_and(|repository| repository.supports_first_byte_usage_fast_path())
    }

    fn usage_worker_should_defer_for_database_pressure(&self) -> bool {
        self.database_pool_summary()
            .as_ref()
            .is_some_and(GatewayDataState::database_pool_summary_under_usage_worker_pressure)
    }

    async fn body_capture_policy(&self) -> Result<UsageBodyCapturePolicy, DataLayerError> {
        let value = match GatewayDataState::find_system_config_value(self, REQUEST_RECORD_LEVEL_KEY)
            .await?
        {
            Some(value) => Some(value),
            None => {
                GatewayDataState::find_system_config_value(self, LEGACY_REQUEST_LOG_LEVEL_KEY)
                    .await?
            }
        };
        let compact_base64_images = GatewayDataState::find_system_config_value(
            self,
            REQUEST_RECORD_COMPACT_BASE64_IMAGES_KEY,
        )
        .await?
        .as_ref()
        .and_then(Value::as_bool)
        .unwrap_or(false);
        let max_body_bytes =
            GatewayDataState::find_system_config_value(self, REQUEST_RECORD_MAX_BODY_SIZE_KB_KEY)
                .await?
                .as_ref()
                .and_then(|value| usage_body_capture_limit_bytes_from_value(Some(value)));
        Ok(UsageBodyCapturePolicy {
            record_level: usage_request_record_level_from_value(value.as_ref()),
            compact_base64_images,
            max_body_bytes,
        })
    }
}

#[async_trait]
impl aether_usage_runtime::ManualProxyNodeCounter for GatewayDataState {
    async fn increment_manual_proxy_node_requests(
        &self,
        node_id: &str,
        total_delta: i64,
        failed_delta: i64,
        latency_ms: Option<i64>,
    ) -> Result<(), DataLayerError> {
        // This API predates incarnation fences and only receives a node id. Read
        // the selected node first so every durable path can bind the delta to
        // the observed generation. If the node disappeared, fail closed rather
        // than allowing a bare id to target a replacement node.
        let Some(node) = self.find_proxy_node(node_id).await? else {
            return Ok(());
        };
        if !node.is_manual {
            return Ok(());
        }
        let expected_tunnel_generation = node.tunnel_generation.trim().to_string();
        if expected_tunnel_generation.is_empty() {
            return Ok(());
        }

        if let Some(repository) = &self.usage_writer {
            let enqueued = repository
                .enqueue_proxy_node_counter_delta(ProxyNodeCounterDelta {
                    node_id: node_id.to_string(),
                    expected_tunnel_generation: Some(expected_tunnel_generation.clone()),
                    total_requests_delta: total_delta,
                    failed_requests_delta: failed_delta,
                    dns_failures_delta: 0,
                    stream_errors_delta: 0,
                })
                .await?;
            if enqueued {
                return Ok(());
            }
        }

        // The legacy increment method has no generation argument and would
        // re-read the current row, which is vulnerable to an id reuse between
        // the read above and the write. Use the fenced traffic mutation as the
        // only fallback. It intentionally omits the legacy latency-only field;
        // preserving counters safely is more important than an unfenced write.
        if let Some(repository) = &self.proxy_node_writer {
            let _ = repository
                .record_traffic(&ProxyNodeTrafficMutation {
                    node_id: node_id.to_string(),
                    expected_tunnel_generation: Some(expected_tunnel_generation),
                    total_requests_delta: total_delta,
                    failed_requests_delta: failed_delta,
                    dns_failures_delta: 0,
                    stream_errors_delta: 0,
                })
                .await?;
        }
        let _ = latency_ms;
        Ok(())
    }
}

#[async_trait]
impl UsageRecordWriter for GatewayDataState {
    fn supports_first_byte_usage_batch(&self) -> bool {
        self.usage_writer
            .as_ref()
            .is_some_and(|repository| repository.supports_first_byte_usage_batch())
    }

    fn first_byte_usage_writer_identity(&self) -> Option<usize> {
        self.usage_writer
            .as_ref()
            .map(|repository| std::sync::Arc::as_ptr(repository) as *const () as usize)
    }

    fn supports_pending_usage_batch(&self) -> bool {
        self.usage_writer
            .as_ref()
            .is_some_and(|repository| repository.supports_pending_usage_batch())
    }

    fn pending_usage_writer_identity(&self) -> Option<usize> {
        self.usage_writer
            .as_ref()
            .map(|repository| std::sync::Arc::as_ptr(repository) as *const () as usize)
    }

    async fn upsert_usage_record(
        &self,
        record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        GatewayDataState::upsert_usage(self, record).await
    }

    async fn upsert_first_byte_usage_record(
        &self,
        record: UpsertUsageRecord,
    ) -> Result<(), DataLayerError> {
        GatewayDataState::upsert_first_byte_usage(self, record).await
    }

    async fn upsert_first_byte_usage_records(
        &self,
        records: Vec<UpsertUsageRecord>,
    ) -> Result<(), DataLayerError> {
        GatewayDataState::upsert_first_byte_usage_many(self, records).await
    }

    async fn upsert_pending_usage_records(
        &self,
        records: Vec<UpsertUsageRecord>,
    ) -> Result<(), DataLayerError> {
        GatewayDataState::upsert_pending_usage_many(self, records).await
    }
}

#[cfg(test)]
mod tests;
