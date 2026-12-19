use super::{AppState, FrontdoorCorsConfig, FrontdoorRuntimeGuardConfig};
use crate::admission::rate_limit::{FrontdoorUserRpmConfig, FrontdoorUserRpmLimiter};
use crate::background::async_task::{
    VideoTaskPollerConfig, VideoTaskService, VideoTaskTruthSourceMode,
};
use crate::data::{GatewayDataConfig, GatewayDataState};
use crate::dispatch::candidates::queue::{
    RequestCandidateQueueConfig, RequestCandidateQueueRuntime,
};
use crate::infrastructure::cache::{
    AuthApiKeyLastUsedCache, AuthContextCache, AuthSnapshotCache, DashboardResponseCache,
    DirectPlanBypassCache, JsonValueCache, OverviewTotalCache, SchedulerAffinityCache,
    SystemConfigCache, ValueCache,
};
use crate::observability::fallback_metrics;
use crate::providers::cli_client_profile::{
    CLAUDE_CODE_CLI_PROFILE, CLI_PROFILES, CODEX_CLI_PROFILE, XAI_CLI_PROFILE,
};
use crate::{provider_transport, usage};
use aether_gateway_frontdoor::HttpConnectionBudget;
use aether_http::{apply_http_client_config, HttpClientConfig};
use aether_runtime_base::ConcurrencyGate;
use aether_runtime_state::{
    MemoryRuntimeStateConfig, RuntimeQueueStore, RuntimeSemaphore, RuntimeState,
};
use dashmap::DashMap;
use std::collections::HashMap;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::time::Duration;
use tokio::sync::{Mutex as TokioMutex, RwLock as TokioRwLock};
use tracing::warn;

fn database_bounded_auth_load_limit(
    configured_limit: Option<usize>,
    database_max_connections: Option<u32>,
) -> Option<usize> {
    configured_limit.map(|configured_limit| {
        let Some(database_max_connections) = database_max_connections else {
            return configured_limit.max(1);
        };
        let database_limit = (database_max_connections as usize / 2).max(1);
        configured_limit.max(1).min(database_limit)
    })
}

impl AppState {
    pub async fn prewarm_codex_client_profile(&self) -> Result<String, String> {
        crate::providers::cli_client_profile::prewarm(&CODEX_CLI_PROFILE, self.runtime_state())
            .await
    }

    pub async fn prewarm_claude_code_client_profile(&self) -> Result<String, String> {
        crate::providers::cli_client_profile::prewarm(
            &CLAUDE_CODE_CLI_PROFILE,
            self.runtime_state(),
        )
        .await
    }

    pub async fn prewarm_xai_client_profile(&self) -> Result<String, String> {
        crate::providers::cli_client_profile::prewarm(&XAI_CLI_PROFILE, self.runtime_state()).await
    }

    pub async fn prewarm_client_profiles(&self) -> Vec<(&'static str, Result<String, String>)> {
        futures_util::future::join_all(CLI_PROFILES.iter().map(|spec| async move {
            (
                spec.client_name(),
                crate::providers::cli_client_profile::prewarm(spec, self.runtime_state()).await,
            )
        }))
        .await
    }

    pub fn spawn_client_profile_cache_sync(&self) -> crate::ClientProfileSyncGuard {
        crate::providers::cli_client_profile::spawn_cache_sync(self.clone())
    }

    pub async fn prewarm_chat_pii_redaction_runtime_config(&self) -> Result<bool, String> {
        crate::privacy::read_chat_pii_redaction_runtime_config(self)
            .await
            .map(|config| config.enabled)
            .map_err(|err| format!("{err:?}"))
    }

    fn usage_worker_queue_for(
        runtime_state: &Arc<RuntimeState>,
    ) -> Option<Arc<dyn RuntimeQueueStore>> {
        let queue: Arc<dyn RuntimeQueueStore> = runtime_state.clone();
        Some(queue)
    }

    pub(crate) fn replace_data_state(&mut self, data: Arc<GatewayDataState>) {
        self.background_data = Arc::new(
            (*data)
                .clone()
                .with_usage_worker_queue(Self::usage_worker_queue_for(&self.runtime_state)),
        );
        self.background_data_isolated = false;
        self.replace_foreground_data_state(data);
    }

    fn replace_data_states(
        &mut self,
        data: Arc<GatewayDataState>,
        background_data: Arc<GatewayDataState>,
        background_data_isolated: bool,
    ) {
        self.background_data = Arc::new(
            (*background_data)
                .clone()
                .with_usage_worker_queue(Self::usage_worker_queue_for(&self.runtime_state)),
        );
        self.background_data_isolated = background_data_isolated;
        self.replace_foreground_data_state(data);
    }

    fn replace_foreground_data_state(&mut self, data: Arc<GatewayDataState>) {
        self.overview_total_cache = Arc::new(OverviewTotalCache::default());
        self.clear_provider_transport_snapshot_cache();
        self.invalidate_scheduler_affinity_cache();
        self.invalidate_auth_context_cache();
        self.candidate_row_page_cache.clear();
        self.candidate_resolved_page_cache.clear();
        self.system_config_cache.clear();
        self.frontdoor_user_rpm.clear_system_default_cache();
        let data = Arc::new(
            (*data)
                .clone()
                .with_usage_worker_queue(Self::usage_worker_queue_for(&self.runtime_state)),
        );
        self.candidate_row_page_cache.clear();
        self.candidate_page_cache.clear();
        self.candidate_resolved_page_cache.clear();
        self.tunnel =
            crate::infrastructure::tunnel::EmbeddedTunnelState::with_data_and_runtime_state(
                Arc::clone(&data),
                self.runtime_state.clone(),
            );
        self.data = data;
        self.configure_request_candidate_queue_from_env();
    }

    pub fn force_close_all_tunnel_proxies(&self) -> usize {
        self.tunnel.request_close_all_proxies()
    }

    pub fn new() -> Result<Self, reqwest::Error> {
        Self::build(None)
    }

    #[cfg(test)]
    pub(crate) fn with_execution_runtime_override_base_url(
        mut self,
        execution_runtime_override_base_url: impl Into<String>,
    ) -> Self {
        self.execution_runtime_override_base_url = Some(
            execution_runtime_override_base_url
                .into()
                .trim_end_matches('/')
                .to_string(),
        )
        .filter(|value| !value.is_empty());
        self
    }

    fn build(execution_runtime_override_base_url: Option<String>) -> Result<Self, reqwest::Error> {
        let runtime_state = Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
        let data = Arc::new(
            GatewayDataState::disabled()
                .with_usage_worker_queue(Self::usage_worker_queue_for(&runtime_state)),
        );
        let client = apply_http_client_config(
            reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none()),
            &HttpClientConfig {
                connect_timeout_ms: Some(10_000),
                request_timeout_ms: Some(300_000),
                http2_adaptive_window: true,
                ..HttpClientConfig::default()
            },
        )
        .build()?;
        let owner_forward_client = apply_http_client_config(
            reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none()),
            &HttpClientConfig {
                connect_timeout_ms: Some(10_000),
                http2_adaptive_window: true,
                ..HttpClientConfig::default()
            },
        )
        .build()?;
        let frontdoor_runtime_guards = Arc::new(FrontdoorRuntimeGuardConfig::from_env());
        let internal_gateway_auth = Arc::new(
            crate::identity::internal_gateway_auth::InternalGatewayAuthConfig::for_process(),
        );
        if internal_gateway_auth.status() == "misconfigured" {
            warn!(
                environment_variable = crate::identity::internal_gateway_auth::INTERNAL_GATEWAY_AUTH_SECRET_ENV,
                "internal gateway control plane is fail-closed because its authentication secret is invalid"
            );
        }
        Ok(Self {
            #[cfg(test)]
            execution_runtime_override_base_url: execution_runtime_override_base_url
                .map(|value| value.trim_end_matches('/').to_string())
                .filter(|value| !value.is_empty()),
            #[cfg(test)]
            execution_runtime_sync_override: None,
            data: Arc::clone(&data),
            background_data: Arc::clone(&data),
            background_data_isolated: false,
            runtime_state: runtime_state.clone(),
            internal_gateway_auth,
            usage_runtime: Arc::new(usage::UsageRuntime::disabled()),
            request_activity: Arc::new(
                crate::observability::request_activity::RequestActivity::default(),
            ),
            execution_activity: Arc::new(
                crate::observability::execution_activity::ExecutionActivity::default(),
            ),
            video_tasks: Arc::new(VideoTaskService::new(
                VideoTaskTruthSourceMode::PythonSyncReport,
            )),
            video_task_poller: None,
            frontdoor_runtime_guards: Arc::clone(&frontdoor_runtime_guards),
            request_body_buffer_budget: Arc::new(tokio::sync::Semaphore::new(
                frontdoor_runtime_guards.request_body_buffer_budget_permits,
            )),
            http_connection_budget: None,
            request_gate: None,
            websocket_connection_gate: None,
            auth_snapshot_load_gate: frontdoor_runtime_guards
                .auth_snapshot_load_gate_limit
                .map(|limit| Arc::new(ConcurrencyGate::new("gateway_auth_snapshot_load", limit))),
            candidate_planning_gate: frontdoor_runtime_guards
                .candidate_planning_gate_limit
                .map(|limit| Arc::new(ConcurrencyGate::new("gateway_candidate_planning", limit))),
            upstream_execution_gate: frontdoor_runtime_guards
                .upstream_execution_gate_limit
                .map(|limit| Arc::new(ConcurrencyGate::new("gateway_upstream_execution", limit))),
            upstream_target_admission: Arc::new(
                crate::admission::upstream::UpstreamTargetAdmission::new(
                    frontdoor_runtime_guards.upstream_target_gate_limit,
                    frontdoor_runtime_guards.internal_gate_queue_budget,
                ),
            ),
            distributed_request_gate: None,
            distributed_websocket_connection_gate: None,
            client,
            owner_forward_client,
            auth_context_cache: Arc::new(AuthContextCache::default()),
            auth_snapshot_cache: Arc::new(AuthSnapshotCache::default()),
            admin_security_blacklist_cache: Arc::new(ValueCache::default()),
            admin_security_whitelist_cache: Arc::new(ValueCache::default()),
            user_model_capability_settings_cache: Arc::new(JsonValueCache::default()),
            user_feature_settings_cache: Arc::new(JsonValueCache::default()),
            auth_api_key_force_capabilities_cache: Arc::new(JsonValueCache::default()),
            auth_api_key_feature_settings_cache: Arc::new(JsonValueCache::default()),
            auth_daily_quota_availability_cache: Arc::new(ValueCache::default()),
            auth_plan_usage_policy_cache: Arc::new(ValueCache::default()),
            auth_wallet_snapshot_cache: Arc::new(ValueCache::default()),
            auth_request_cost_upper_bound_cache: Arc::new(ValueCache::default()),
            provider_quota_snapshot_cache: Arc::new(ValueCache::default()),
            user_groups_for_user_cache: Arc::new(ValueCache::default()),
            routing_group_selection_cache: Arc::new(ValueCache::default()),
            auth_api_key_last_used_cache: Arc::new(AuthApiKeyLastUsedCache::default()),
            oauth_refresh: Arc::new(provider_transport::LocalOAuthRefreshCoordinator::new()),
            direct_plan_bypass_cache: Arc::new(DirectPlanBypassCache::default()),
            scheduler_affinity_cache: Arc::new(SchedulerAffinityCache::default()),
            scheduler_affinity_epoch: Arc::new(AtomicU64::new(0)),
            dashboard_response_cache: Arc::new(DashboardResponseCache::default()),
            overview_total_cache: Arc::new(OverviewTotalCache::default()),
            system_config_cache: Arc::new(SystemConfigCache::default()),
            endpoint_response_header_rules_cache: Arc::new(JsonValueCache::default()),
            candidate_row_page_cache: Arc::new(
                crate::infrastructure::cache::CandidateRowPageCache::default(),
            ),
            candidate_page_cache: Arc::new(
                crate::infrastructure::cache::CandidatePageCache::default(),
            ),
            candidate_resolved_page_cache: Arc::new(
                crate::infrastructure::cache::CandidateResolvedPageCache::default(),
            ),
            chat_pii_redaction_runtime_config_cache:
                crate::privacy::new_chat_pii_redaction_runtime_config_cache(),
            fallback_metrics: Arc::new(fallback_metrics::GatewayFallbackMetrics::default()),
            console_compatibility: Arc::default(),
            usage_counter_flush_metrics: Arc::new(
                crate::background::maintenance::UsageCounterFlushRuntimeMetrics::default(),
            ),
            task_supervisor_metrics:
                crate::background::task_runtime::TaskSupervisorMetrics::default(),
            process_resource_monitor: Arc::new(
                crate::observability::process_metrics::GatewayProcessResourceMonitor::new(),
            ),
            metric_snapshot: Arc::new(TokioRwLock::new(None)),
            metric_snapshot_refresh: Arc::new(TokioMutex::new(())),
            usage_counter_exact_health_metric_snapshot: Arc::new(TokioRwLock::new(None)),
            usage_counter_exact_health_metric_last_attempt: Arc::new(StdMutex::new(None)),
            usage_counter_exact_health_metric_refresh: Arc::new(TokioMutex::new(())),
            request_candidate_queue: None,
            frontdoor_cors: None,
            frontdoor_user_rpm: Arc::new(FrontdoorUserRpmLimiter::new(
                FrontdoorUserRpmConfig::default(),
            )),
            tunnel: crate::infrastructure::tunnel::EmbeddedTunnelState::with_data_and_runtime_state(
                data,
                runtime_state.clone(),
            ),
            provider_transport_snapshot_cache: Arc::new(aether_cache::ExpiringMap::new()),
            provider_transport_snapshot_cache_generation: Arc::new(AtomicU64::new(0)),
            provider_transport_snapshot_inflight: Arc::new(DashMap::new()),
            provider_key_rpm_resets: Arc::new(StdMutex::new(HashMap::new())),
            local_execution_runtime_miss_diagnostics: Arc::new(DashMap::new()),
            admin_monitoring_error_stats_reset_at: Arc::new(StdMutex::new(None)),
            provider_delete_tasks: Arc::new(StdMutex::new(HashMap::new())),
            pool_quota_probe_replenish: Arc::new(
                crate::background::maintenance::PoolQuotaProbeReplenishCoordinator::default(),
            ),
            #[cfg(test)]
            turnstile_siteverify_url_override: None,
            #[cfg(test)]
            turnstile_siteverify_timeout_override: None,
            #[cfg(test)]
            provider_oauth_state_store: None,
            #[cfg(test)]
            provider_oauth_device_session_store: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            provider_oauth_batch_task_store: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            auth_session_store: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            auth_email_verification_store: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            auth_email_delivery_store: Some(Arc::new(StdMutex::new(Vec::new()))),
            #[cfg(test)]
            auth_user_store: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            auth_user_model_capability_store: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            auth_wallet_store: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            auth_wallet_adjustment_error_for_tests: None,
            #[cfg(test)]
            auth_wallet_lookup_error_for_tests: None,
            #[cfg(test)]
            auth_wallet_batch_store_for_tests: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            auth_wallet_batch_operation_lock_for_tests: Arc::new(TokioMutex::new(())),
            #[cfg(test)]
            auth_wallet_batch_failure_record_error_for_tests: None,
            #[cfg(test)]
            admin_wallet_payment_order_store: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            admin_payment_callback_store: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            admin_wallet_transaction_store: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            admin_wallet_refund_store: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            admin_billing_rule_store: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            admin_billing_collector_store: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            admin_security_blacklist_store: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            admin_security_whitelist_store: Some(Arc::new(StdMutex::new(
                std::collections::BTreeSet::new(),
            ))),
            #[cfg(test)]
            admin_monitoring_cache_affinity_store: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            admin_monitoring_redis_key_store: Some(Arc::new(StdMutex::new(HashMap::new()))),
            #[cfg(test)]
            provider_oauth_token_url_overrides: Arc::new(StdMutex::new(HashMap::new())),
        })
    }

    pub const fn execution_runtime_configured(&self) -> bool {
        true
    }

    pub(crate) fn internal_gateway_auth_status(&self) -> &'static str {
        self.internal_gateway_auth.status()
    }

    #[cfg(test)]
    pub(crate) fn execution_runtime_override_base_url(&self) -> Option<&str> {
        self.execution_runtime_override_base_url.as_deref()
    }

    pub fn with_data_config(
        self,
        config: GatewayDataConfig,
    ) -> Result<Self, aether_data_runtime::DataLayerError> {
        self.with_data_config_and_background_isolation(config, true)
    }

    pub fn with_data_config_and_background_isolation(
        mut self,
        config: GatewayDataConfig,
        isolate_background: bool,
    ) -> Result<Self, aether_data_runtime::DataLayerError> {
        let (foreground_config, background_config) = if isolate_background {
            config.split_runtime_pools()
        } else {
            (config, None)
        };
        let auth_load_limit = database_bounded_auth_load_limit(
            self.frontdoor_runtime_guards.auth_snapshot_load_gate_limit,
            foreground_config
                .database()
                .map(|database| database.pool.max_connections),
        );
        self.auth_snapshot_load_gate = auth_load_limit
            .map(|limit| Arc::new(ConcurrencyGate::new("gateway_auth_snapshot_load", limit)));
        let background_data_isolated = background_config.is_some();
        let foreground_data = Arc::new(GatewayDataState::from_config(foreground_config)?);
        let background_data = match background_config {
            Some(config) => Arc::new(GatewayDataState::from_config(config)?),
            None => foreground_data.clone(),
        };
        self.replace_data_states(foreground_data, background_data, background_data_isolated);
        Ok(self)
    }

    pub fn with_tunnel_identity(
        mut self,
        instance_id: impl Into<String>,
        relay_base_url: Option<impl Into<String>>,
    ) -> Self {
        self.tunnel = crate::infrastructure::tunnel::EmbeddedTunnelState::with_data_identity_and_runtime_state(
            Arc::clone(&self.data),
            instance_id,
            relay_base_url,
            90,
            self.runtime_state.clone(),
        );
        self
    }

    pub fn with_video_task_truth_source_mode(mut self, mode: VideoTaskTruthSourceMode) -> Self {
        self.video_tasks = Arc::new(self.video_tasks.with_truth_source_mode(mode));
        self
    }

    pub fn with_usage_runtime_config(
        mut self,
        config: usage::UsageRuntimeConfig,
    ) -> Result<Self, aether_data_runtime::DataLayerError> {
        self.usage_runtime = Arc::new(usage::UsageRuntime::new(config)?);
        Ok(self)
    }

    pub fn with_video_task_poller_config(mut self, interval: Duration, batch_size: usize) -> Self {
        self.video_task_poller = Some(VideoTaskPollerConfig {
            interval,
            batch_size: batch_size.max(1),
        });
        self
    }

    pub fn with_http_connection_budget(mut self, budget: Arc<HttpConnectionBudget>) -> Self {
        self.http_connection_budget = Some(budget);
        self
    }

    pub fn with_request_concurrency_limit(mut self, limit: usize) -> Self {
        let limit = limit.max(1);
        self.request_gate = Some(Arc::new(ConcurrencyGate::new("gateway_requests", limit)));
        if self.websocket_connection_gate.is_none() {
            self.websocket_connection_gate = Some(Arc::new(ConcurrencyGate::new(
                "gateway_websocket_connections",
                limit,
            )));
        }
        self
    }

    pub fn with_websocket_connection_limit(mut self, limit: usize) -> Self {
        self.websocket_connection_gate = Some(Arc::new(ConcurrencyGate::new(
            "gateway_websocket_connections",
            limit.max(1),
        )));
        self
    }

    pub fn with_runtime_state(mut self, runtime_state: Arc<RuntimeState>) -> Self {
        if !Arc::ptr_eq(&self.runtime_state, &runtime_state) {
            self.pool_quota_probe_replenish = Arc::new(
                crate::background::maintenance::PoolQuotaProbeReplenishCoordinator::default(),
            );
        }
        self.runtime_state = runtime_state;
        self.admin_security_blacklist_cache.clear();
        self.admin_security_whitelist_cache.clear();
        self.data = Arc::new(
            (*self.data)
                .clone()
                .with_usage_worker_queue(Self::usage_worker_queue_for(&self.runtime_state)),
        );
        self.background_data = Arc::new(
            (*self.background_data)
                .clone()
                .with_usage_worker_queue(Self::usage_worker_queue_for(&self.runtime_state)),
        );
        self.tunnel =
            crate::infrastructure::tunnel::EmbeddedTunnelState::with_data_and_runtime_state(
                Arc::clone(&self.data),
                self.runtime_state.clone(),
            );
        self
    }

    fn configure_request_candidate_queue_from_env(&mut self) {
        let config = RequestCandidateQueueConfig::from_env();
        self.request_candidate_queue = if config.async_enabled() {
            if tokio::runtime::Handle::try_current().is_err() {
                warn!(
                    event_name = "request_candidate_async_queue_unavailable",
                    log_type = "ops",
                    "request candidate async queue requested outside a Tokio runtime; falling back to sync persistence"
                );
                None
            } else {
                self.request_candidate_queue_data_state()
                    .request_candidate_writer()
                    .map(|writer| RequestCandidateQueueRuntime::spawn(writer, config))
            }
        } else {
            None
        };
    }

    fn request_candidate_queue_data_state(&self) -> &Arc<GatewayDataState> {
        if self.background_data_isolated {
            &self.background_data
        } else {
            &self.data
        }
    }

    /// Route lifecycle writes away from foreground traffic when an isolated
    /// background pool is configured. With shared pools this returns the same
    /// state as the foreground path, preserving existing behavior.
    pub(crate) fn usage_lifecycle_data_state(&self) -> &Arc<GatewayDataState> {
        if self.background_data_isolated {
            &self.background_data
        } else {
            &self.data
        }
    }

    pub fn with_distributed_request_concurrency_gate(mut self, gate: RuntimeSemaphore) -> Self {
        self.distributed_request_gate = Some(Arc::new(gate));
        self
    }

    pub fn with_distributed_websocket_connection_gate(mut self, gate: RuntimeSemaphore) -> Self {
        self.distributed_websocket_connection_gate = Some(Arc::new(gate));
        self
    }

    pub fn with_frontdoor_cors_config(mut self, config: FrontdoorCorsConfig) -> Self {
        self.frontdoor_cors = Some(Arc::new(config));
        self
    }

    pub fn with_frontdoor_user_rpm_config(mut self, config: FrontdoorUserRpmConfig) -> Self {
        self.frontdoor_user_rpm = Arc::new(FrontdoorUserRpmLimiter::new(config));
        self
    }

    pub fn has_data_backends(&self) -> bool {
        self.data.has_backends()
    }

    pub(crate) fn has_auth_api_key_reader(&self) -> bool {
        self.data.has_auth_api_key_reader()
    }

    pub(crate) fn has_proxy_node_reader(&self) -> bool {
        self.data.has_proxy_node_reader()
    }

    pub(crate) fn has_proxy_node_writer(&self) -> bool {
        self.data.has_proxy_node_writer()
    }

    pub(crate) fn frontdoor_cors(&self) -> Option<Arc<FrontdoorCorsConfig>> {
        self.frontdoor_cors.clone()
    }

    pub(crate) fn frontdoor_user_rpm(&self) -> Arc<FrontdoorUserRpmLimiter> {
        Arc::clone(&self.frontdoor_user_rpm)
    }

    pub fn has_auth_api_key_data_reader(&self) -> bool {
        self.data.has_auth_api_key_reader()
    }

    pub fn has_gemini_file_mapping_data_reader(&self) -> bool {
        self.data.has_gemini_file_mapping_reader()
    }

    pub fn has_gemini_file_mapping_data_writer(&self) -> bool {
        self.data.has_gemini_file_mapping_writer()
    }

    pub fn has_redis_data_backend(&self) -> bool {
        self.runtime_state.is_redis()
    }

    pub fn with_video_task_store_path(
        mut self,
        path: impl Into<std::path::PathBuf>,
    ) -> std::io::Result<Self> {
        let encryption_key = self.data.encryption_key().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "AETHER_GATEWAY_VIDEO_TASK_STORE_PATH requires a configured encryption key",
            )
        })?;
        self.video_tasks = Arc::new(VideoTaskService::with_file_store(
            self.video_tasks.truth_source_mode(),
            path,
            encryption_key,
        )?);
        Ok(self)
    }
}

#[cfg(test)]
mod tests;
