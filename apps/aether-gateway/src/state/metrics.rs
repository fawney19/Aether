use super::app::METRIC_SNAPSHOT_TTL;
use super::AppState;
use crate::observability::fallback_metrics;
use aether_data_contracts::repository::usage::{
    UsageCounterHealthSnapshot, UsageCounterPendingHealthSnapshot,
};
use aether_runtime_base::{service_up_sample, MetricKind, MetricLabel, MetricSample};
use std::sync::Arc;
use std::time::Duration;
use tracing::warn;

mod services;
use self::services::{http_connection_metric_samples, task_supervisor_metric_samples};
mod postgres;
use self::postgres::{
    background_database_pool_metric_samples, database_pool_metric_samples,
    postgres_activity_group_metric_samples, postgres_activity_group_unavailable_metric_samples,
    postgres_observability_metric_samples, postgres_observability_unavailable_metric_samples,
};
mod redis;
use self::redis::redis_runtime_metric_samples;
mod usage;
use self::usage::usage_runtime_metric_samples;
mod counters;
use self::counters::{
    merge_usage_counter_health_snapshots, usage_counter_exact_health_metric_samples,
    usage_counter_pending_health_metric_samples_with_timeout,
    usage_queue_health_metric_samples_with_timeout,
};

const METRIC_SNAPSHOT_REFRESH_TIMEOUT: Duration = Duration::from_secs(4);
const METRIC_SNAPSHOT_PREWARM_TIMEOUT: Duration = Duration::from_secs(12);
// Dependency collection runs behind the stale-while-revalidate snapshot and on the isolated
// background pool, so this budget does not extend the HTTP scrape latency. Keep enough headroom
// for a short executor or host scheduling pause at the 10k-stream fan-in point while remaining
// below the outer snapshot refresh deadline.
const POSTGRES_OBSERVABILITY_METRICS_TIMEOUT: Duration = Duration::from_secs(2);
const POSTGRES_ACTIVITY_GROUP_METRICS_TIMEOUT: Duration = Duration::from_secs(2);
const POSTGRES_ACTIVITY_GROUP_METRICS_LIMIT: i64 = 8;
const REDIS_RUNTIME_METRICS_TIMEOUT: Duration = Duration::from_secs(2);
const DISTRIBUTED_CONCURRENCY_METRICS_TIMEOUT: Duration = Duration::from_millis(500);
const USAGE_QUEUE_HEALTH_METRICS_TIMEOUT: Duration = Duration::from_secs(2);
const USAGE_COUNTER_HEALTH_METRICS_TIMEOUT: Duration = Duration::from_secs(2);
const USAGE_COUNTER_EXACT_HEALTH_METRICS_TIMEOUT: Duration = Duration::from_secs(10);
const USAGE_COUNTER_EXACT_HEALTH_METRICS_TTL: Duration = Duration::from_secs(5 * 60);
const USAGE_COUNTER_EXACT_HEALTH_METRICS_MAX_STALENESS: Duration = Duration::from_secs(10 * 60);
const USAGE_COUNTER_EXACT_HEALTH_METRICS_RETRY_BACKOFF: Duration = Duration::from_secs(5);

impl AppState {
    pub(crate) fn admin_monitoring_error_stats_reset_at(&self) -> Option<u64> {
        *self
            .admin_monitoring_error_stats_reset_at
            .lock()
            .expect("admin monitoring error stats reset cache should lock")
    }

    pub(crate) fn mark_admin_monitoring_error_stats_reset(&self, now_unix_secs: u64) {
        let mut reset_at = self
            .admin_monitoring_error_stats_reset_at
            .lock()
            .expect("admin monitoring error stats reset cache should lock");
        *reset_at = Some(now_unix_secs);
    }

    pub(crate) async fn metric_samples(&self) -> Vec<MetricSample> {
        let now = std::time::Instant::now();
        let snapshot = self.metric_snapshot.read().await.clone();
        let needs_refresh = snapshot.as_ref().is_none_or(|(created_at, _)| {
            now.saturating_duration_since(*created_at) >= METRIC_SNAPSHOT_TTL
        });
        if needs_refresh {
            self.spawn_metric_snapshot_refresh();
        }
        let mut samples = snapshot
            .map(|(_, samples)| samples)
            .unwrap_or_else(|| vec![service_up_sample("aether-gateway")]);
        self.console_compatibility.append_to(&mut samples);
        samples
    }

    pub async fn prewarm_metric_snapshot(&self) -> bool {
        self.prewarm_metric_snapshot_with_exact_refresh(
            self.refresh_usage_counter_exact_health_metric_snapshot(),
        )
        .await
    }

    async fn prewarm_metric_snapshot_with_exact_refresh<F>(&self, exact_refresh: F) -> bool
    where
        F: std::future::Future<Output = Result<(), aether_data_runtime::DataLayerError>>,
    {
        match tokio::time::timeout(METRIC_SNAPSHOT_PREWARM_TIMEOUT, async {
            let _refresh_guard = self.metric_snapshot_refresh.lock().await;
            let _exact_health_guard = self.usage_counter_exact_health_metric_refresh.lock().await;
            let exact_refresh_result = exact_refresh.await;
            self.collect_and_store_metric_snapshot().await;
            exact_refresh_result
        })
        .await
        {
            Ok(Ok(())) => true,
            Ok(Err(_)) => false,
            Err(_) => {
                warn!(
                    timeout_ms = METRIC_SNAPSHOT_PREWARM_TIMEOUT.as_millis() as u64,
                    "gateway metric snapshot prewarm timed out; startup will continue"
                );
                false
            }
        }
    }

    fn spawn_metric_snapshot_refresh(&self) {
        let Ok(refresh_guard) = Arc::clone(&self.metric_snapshot_refresh).try_lock_owned() else {
            return;
        };
        let state = self.clone();
        tokio::spawn(async move {
            let _refresh_guard = refresh_guard;
            let now = std::time::Instant::now();
            if state
                .metric_snapshot
                .read()
                .await
                .as_ref()
                .is_some_and(|(created_at, _)| {
                    now.saturating_duration_since(*created_at) < METRIC_SNAPSHOT_TTL
                })
            {
                return;
            }
            if tokio::time::timeout(
                METRIC_SNAPSHOT_REFRESH_TIMEOUT,
                state.collect_and_store_metric_snapshot(),
            )
            .await
            .is_err()
            {
                warn!(
                    timeout_ms = METRIC_SNAPSHOT_REFRESH_TIMEOUT.as_millis() as u64,
                    "gateway metric snapshot background refresh timed out; retaining stale snapshot"
                );
            }
        });
    }

    async fn collect_and_store_metric_snapshot(&self) {
        let samples = self.collect_metric_samples().await;
        *self.metric_snapshot.write().await = Some((std::time::Instant::now(), samples));
    }

    fn mark_usage_counter_exact_health_metric_attempt(&self) {
        *self
            .usage_counter_exact_health_metric_last_attempt
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(std::time::Instant::now());
    }

    fn usage_counter_exact_health_metric_refresh_is_due(
        &self,
        snapshot_created_at: Option<std::time::Instant>,
    ) -> bool {
        let now = std::time::Instant::now();
        if snapshot_created_at.is_some_and(|created_at| {
            now.saturating_duration_since(created_at) < USAGE_COUNTER_EXACT_HEALTH_METRICS_TTL
        }) {
            return false;
        }
        let last_attempt = *self
            .usage_counter_exact_health_metric_last_attempt
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        last_attempt.is_none_or(|last_attempt| {
            now.saturating_duration_since(last_attempt)
                >= USAGE_COUNTER_EXACT_HEALTH_METRICS_RETRY_BACKOFF
        })
    }

    fn spawn_usage_counter_exact_health_metric_refresh(
        &self,
        snapshot_created_at: Option<std::time::Instant>,
    ) {
        if !self.usage_counter_exact_health_metric_refresh_is_due(snapshot_created_at) {
            return;
        }
        let Ok(refresh_guard) =
            Arc::clone(&self.usage_counter_exact_health_metric_refresh).try_lock_owned()
        else {
            return;
        };
        self.mark_usage_counter_exact_health_metric_attempt();
        let state = self.clone();
        tokio::spawn(async move {
            let _refresh_guard = refresh_guard;
            let _ = state
                .refresh_usage_counter_exact_health_metric_snapshot()
                .await;
        });
    }

    async fn refresh_usage_counter_exact_health_metric_snapshot(
        &self,
    ) -> Result<(), aether_data_runtime::DataLayerError> {
        match tokio::time::timeout(
            USAGE_COUNTER_EXACT_HEALTH_METRICS_TIMEOUT,
            self.background_data.read_usage_counter_health(),
        )
        .await
        {
            Ok(Ok(snapshot)) => {
                *self
                    .usage_counter_exact_health_metric_snapshot
                    .write()
                    .await = Some((std::time::Instant::now(), snapshot));
                Ok(())
            }
            Ok(Err(err)) => {
                warn!(
                    error = %err,
                    "usage counter exact health metric refresh failed; retaining cached exact metrics"
                );
                Err(err)
            }
            Err(_) => {
                warn!(
                    timeout_ms = USAGE_COUNTER_EXACT_HEALTH_METRICS_TIMEOUT.as_millis() as u64,
                    "usage counter exact health metric refresh timed out; retaining cached exact metrics"
                );
                Err(aether_data_runtime::DataLayerError::TimedOut(
                    "usage counter exact health snapshot refresh".to_string(),
                ))
            }
        }
    }

    pub(crate) async fn read_cached_usage_counter_health(
        &self,
    ) -> Result<UsageCounterHealthSnapshot, aether_data_runtime::DataLayerError> {
        let mut cached = self
            .usage_counter_exact_health_metric_snapshot
            .read()
            .await
            .clone();
        let now = std::time::Instant::now();
        let mut exact = cached.as_ref().and_then(|(created_at, snapshot)| {
            (now.saturating_duration_since(*created_at)
                <= USAGE_COUNTER_EXACT_HEALTH_METRICS_MAX_STALENESS)
                .then(|| snapshot.clone())
        });
        if exact.is_some() {
            let snapshot_created_at = cached.as_ref().map(|(created_at, _)| *created_at);
            if self.usage_counter_exact_health_metric_refresh_is_due(snapshot_created_at) {
                self.spawn_usage_counter_exact_health_metric_refresh(snapshot_created_at);
            }
        } else {
            let _refresh_guard = self.usage_counter_exact_health_metric_refresh.lock().await;
            cached = self
                .usage_counter_exact_health_metric_snapshot
                .read()
                .await
                .clone();
            let now = std::time::Instant::now();
            exact = cached.as_ref().and_then(|(created_at, snapshot)| {
                (now.saturating_duration_since(*created_at)
                    <= USAGE_COUNTER_EXACT_HEALTH_METRICS_MAX_STALENESS)
                    .then(|| snapshot.clone())
            });
            if exact.is_none() {
                let snapshot_created_at = cached.as_ref().map(|(created_at, _)| *created_at);
                if !self.usage_counter_exact_health_metric_refresh_is_due(snapshot_created_at) {
                    return Err(aether_data_runtime::DataLayerError::TimedOut(
                        "usage counter exact health snapshot is unavailable or too stale after a recent refresh attempt"
                            .to_string(),
                    ));
                }
                self.mark_usage_counter_exact_health_metric_attempt();
                self.refresh_usage_counter_exact_health_metric_snapshot()
                    .await?;
                exact = self
                    .usage_counter_exact_health_metric_snapshot
                    .read()
                    .await
                    .as_ref()
                    .map(|(_, snapshot)| snapshot.clone());
            }
        }

        let exact = exact.ok_or_else(|| {
            aether_data_runtime::DataLayerError::UnexpectedValue(
                "usage counter exact health refresh completed without a snapshot".to_string(),
            )
        })?;
        let pending = tokio::time::timeout(
            USAGE_COUNTER_HEALTH_METRICS_TIMEOUT,
            self.background_data.read_usage_counter_pending_health(),
        )
        .await
        .map_err(|_| {
            aether_data_runtime::DataLayerError::TimedOut(
                "usage counter pending health snapshot refresh".to_string(),
            )
        })??;
        Ok(merge_usage_counter_health_snapshots(pending, exact))
    }

    async fn usage_counter_exact_health_metric_samples(&self) -> Vec<MetricSample> {
        let snapshot = self
            .usage_counter_exact_health_metric_snapshot
            .read()
            .await
            .clone();
        let snapshot_created_at = snapshot.as_ref().map(|(created_at, _)| *created_at);
        if self.usage_counter_exact_health_metric_refresh_is_due(snapshot_created_at) {
            self.spawn_usage_counter_exact_health_metric_refresh(snapshot_created_at);
        }
        snapshot
            .as_ref()
            .map(|(created_at, snapshot)| {
                usage_counter_exact_health_metric_samples(
                    snapshot,
                    std::time::Instant::now()
                        .saturating_duration_since(*created_at)
                        .as_secs(),
                )
            })
            .unwrap_or_else(|| {
                vec![MetricSample::new(
                    "usage_counter_exact_health_unavailable",
                    "Whether the low-frequency exact usage counter health snapshot is unavailable.",
                    MetricKind::Gauge,
                    1,
                )]
            })
    }

    async fn collect_metric_samples(&self) -> Vec<MetricSample> {
        let mut samples = vec![service_up_sample("aether-gateway")];
        let request_body_buffer_budget_bytes = self
            .frontdoor_runtime_guards
            .request_body_buffer_budget_bytes;
        let request_body_buffer_available_bytes = self
            .request_body_buffer_budget
            .available_permits()
            .saturating_mul(super::REQUEST_BODY_BUFFER_PERMIT_BYTES)
            .min(request_body_buffer_budget_bytes);
        samples.extend([
            MetricSample::new(
                "request_body_buffer_budget_bytes",
                "Configured weighted request body buffering budget in bytes.",
                MetricKind::Gauge,
                u64::try_from(request_body_buffer_budget_bytes).unwrap_or(u64::MAX),
            ),
            MetricSample::new(
                "request_body_buffer_available_bytes",
                "Currently available weighted request body buffering budget in bytes.",
                MetricKind::Gauge,
                u64::try_from(request_body_buffer_available_bytes).unwrap_or(u64::MAX),
            ),
            MetricSample::new(
                "request_body_buffer_in_use_bytes",
                "Currently reserved weighted request body buffering budget in bytes.",
                MetricKind::Gauge,
                u64::try_from(
                    request_body_buffer_budget_bytes
                        .saturating_sub(request_body_buffer_available_bytes),
                )
                .unwrap_or(u64::MAX),
            ),
        ]);
        if let Some(budget) = &self.http_connection_budget {
            samples.extend(http_connection_metric_samples(&budget.snapshot()));
        }
        if let Some(snapshot) = self.request_concurrency_snapshot() {
            samples.extend(snapshot.to_metric_samples("gateway_requests"));
        }
        if let Some(snapshot) = self.websocket_connection_concurrency_snapshot() {
            samples.extend(snapshot.to_metric_samples("gateway_websocket_connections"));
        }
        if let Some(snapshot) = self.auth_snapshot_load_concurrency_snapshot() {
            samples.extend(snapshot.to_metric_samples("gateway_auth_snapshot_load"));
        }
        if let Some(snapshot) = self.candidate_planning_concurrency_snapshot() {
            samples.extend(snapshot.to_metric_samples("gateway_candidate_planning"));
        }
        if let Some(snapshot) = self.upstream_execution_concurrency_snapshot() {
            samples.extend(snapshot.to_metric_samples("gateway_upstream_execution"));
        }
        if let Some(summary) = self.data.database_pool_summary() {
            samples.extend(database_pool_metric_samples(&summary));
        }
        samples.push(MetricSample::new(
            "background_database_pool_isolated",
            "Whether background workers use a database pool isolated from foreground traffic.",
            MetricKind::Gauge,
            u64::from(self.background_data_isolated),
        ));
        if self.background_data_isolated {
            if let Some(summary) = self.background_data.database_pool_summary() {
                samples.extend(background_database_pool_metric_samples(&summary));
            }
        }
        let distributed_request_metrics = async {
            let Some(gate) = self.distributed_request_gate.as_ref() else {
                return Vec::new();
            };
            match tokio::time::timeout(DISTRIBUTED_CONCURRENCY_METRICS_TIMEOUT, gate.snapshot())
                .await
            {
                Ok(Ok(snapshot)) => snapshot.to_metric_samples("gateway_requests_distributed"),
                Ok(Err(_)) | Err(_) => vec![MetricSample::new(
                    "concurrency_unavailable",
                    "Whether the distributed concurrency gate is currently unavailable.",
                    MetricKind::Gauge,
                    1,
                )
                .with_labels(vec![MetricLabel::new(
                    "gate",
                    "gateway_requests_distributed",
                )])],
            }
        };
        let distributed_websocket_connection_metrics = async {
            let Some(gate) = self.distributed_websocket_connection_gate.as_ref() else {
                return Vec::new();
            };
            match tokio::time::timeout(DISTRIBUTED_CONCURRENCY_METRICS_TIMEOUT, gate.snapshot())
                .await
            {
                Ok(Ok(snapshot)) => {
                    snapshot.to_metric_samples("gateway_websocket_connections_distributed")
                }
                Ok(Err(_)) | Err(_) => vec![MetricSample::new(
                    "concurrency_unavailable",
                    "Whether the distributed concurrency gate is currently unavailable.",
                    MetricKind::Gauge,
                    1,
                )
                .with_labels(vec![MetricLabel::new(
                    "gate",
                    "gateway_websocket_connections_distributed",
                )])],
            }
        };
        let postgres_observability_metrics = async {
            match tokio::time::timeout(
                POSTGRES_OBSERVABILITY_METRICS_TIMEOUT,
                self.background_data.postgres_observability_snapshot(),
            )
            .await
            {
                Ok(Ok(snapshot)) => postgres_observability_metric_samples(snapshot.as_ref()),
                Ok(Err(_)) | Err(_) => postgres_observability_unavailable_metric_samples(),
            }
        };
        let postgres_activity_group_metrics = async {
            match tokio::time::timeout(
                POSTGRES_ACTIVITY_GROUP_METRICS_TIMEOUT,
                self.background_data
                    .postgres_activity_groups(POSTGRES_ACTIVITY_GROUP_METRICS_LIMIT),
            )
            .await
            {
                Ok(Ok(groups)) => postgres_activity_group_metric_samples(&groups),
                Ok(Err(_)) | Err(_) => postgres_activity_group_unavailable_metric_samples(),
            }
        };
        let redis_runtime_metrics = async {
            match tokio::time::timeout(
                REDIS_RUNTIME_METRICS_TIMEOUT,
                self.runtime_state.redis_diagnostics(),
            )
            .await
            {
                Ok(Ok(snapshot)) => redis_runtime_metric_samples(snapshot.as_ref(), false),
                Ok(Err(_)) | Err(_) => {
                    redis_runtime_metric_samples(None, self.runtime_state.is_redis())
                }
            }
        };
        let usage_queue_health_metrics = usage_queue_health_metric_samples_with_timeout(
            USAGE_QUEUE_HEALTH_METRICS_TIMEOUT,
            self.usage_runtime
                .queue_health_snapshot(self.background_data.as_ref()),
        );
        let usage_counter_pending_health_metrics =
            usage_counter_pending_health_metric_samples_with_timeout(
                USAGE_COUNTER_HEALTH_METRICS_TIMEOUT,
                self.background_data.read_usage_counter_pending_health(),
                crate::infrastructure::clock::current_unix_secs(),
            );
        let (
            distributed_request_metrics,
            distributed_websocket_connection_metrics,
            postgres_observability_metrics,
            postgres_activity_group_metrics,
            redis_runtime_metrics,
            usage_queue_health_metrics,
            usage_counter_pending_health_metrics,
        ) = tokio::join!(
            distributed_request_metrics,
            distributed_websocket_connection_metrics,
            postgres_observability_metrics,
            postgres_activity_group_metrics,
            redis_runtime_metrics,
            usage_queue_health_metrics,
            usage_counter_pending_health_metrics,
        );
        samples.extend(distributed_request_metrics);
        samples.extend(distributed_websocket_connection_metrics);
        samples.extend(postgres_observability_metrics);
        samples.extend(postgres_activity_group_metrics);
        samples.extend(redis_runtime_metrics);
        samples.extend(usage_queue_health_metrics);
        samples.extend(usage_counter_pending_health_metrics);
        if let Some(queue) = self.request_candidate_queue.as_ref() {
            samples.extend(queue.metric_samples());
        }
        samples.extend(usage_runtime_metric_samples(
            &self.usage_runtime.metrics_snapshot(),
        ));
        samples.extend(self.usage_counter_exact_health_metric_samples().await);
        samples.extend(self.usage_counter_flush_metrics.metric_samples());
        samples.extend(task_supervisor_metric_samples(
            &self.task_supervisor_metrics.snapshot(),
        ));
        samples.extend(crate::observability::tokio_metrics::gateway_tokio_runtime_metric_samples());
        samples.extend(aether_runtime_base::logging_metric_samples());
        samples.extend(
            crate::execution::runtime::transport::direct_reqwest_client_cache_metric_samples(),
        );
        samples.extend(self.upstream_target_admission.metric_samples());
        let probe_replenish = self.pool_quota_probe_replenish.snapshot();
        samples.extend([
            MetricSample::new(
                "pool_quota_probe_replenish_provider_capacity",
                "Maximum providers with an active local request-triggered probe task.",
                MetricKind::Gauge,
                probe_replenish.capacity as u64,
            ),
            MetricSample::new(
                "pool_quota_probe_replenish_active_providers",
                "Providers with an active local request-triggered probe task.",
                MetricKind::Gauge,
                probe_replenish.active as u64,
            ),
            MetricSample::new(
                "pool_quota_probe_replenish_started_total",
                "Local request-triggered provider probe tasks admitted.",
                MetricKind::Counter,
                probe_replenish.started_total,
            ),
            MetricSample::new(
                "pool_quota_probe_replenish_coalesced_total",
                "Request triggers merged into an existing local provider probe task.",
                MetricKind::Counter,
                probe_replenish.coalesced_total,
            ),
            MetricSample::new(
                "pool_quota_probe_replenish_capacity_rejected_total",
                "Request-triggered probe tasks skipped because the local provider limit was reached.",
                MetricKind::Counter,
                probe_replenish.capacity_rejected_total,
            ),
        ]);
        samples.extend(crate::infrastructure::cache::candidate_page_cache_metric_samples());
        samples.extend(crate::observability::stage_metrics::gateway_stage_metric_samples());
        samples.extend(self.tunnel.metric_samples());
        samples.extend(self.fallback_metrics.metric_samples());
        samples.extend(self.process_resource_monitor.metric_samples());
        samples.extend(crate::observability::allocator_metrics::gateway_allocator_metric_samples());
        samples
    }
}

#[cfg(test)]
mod tests;
