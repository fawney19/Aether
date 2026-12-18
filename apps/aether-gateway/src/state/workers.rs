use super::AppState;
use crate::background::async_task::spawn_video_task_poller;
use crate::background::maintenance::spawn_account_self_check_worker;
use crate::background::maintenance::spawn_audit_cleanup_worker;
use crate::background::maintenance::spawn_db_maintenance_worker;
use crate::background::maintenance::spawn_fixed_provider_reconciliation_task;
use crate::background::maintenance::spawn_gemini_file_mapping_cleanup_worker;
use crate::background::maintenance::spawn_oauth_token_refresh_worker;
use crate::background::maintenance::spawn_pending_cleanup_worker;
use crate::background::maintenance::spawn_pool_monitor_worker;
use crate::background::maintenance::spawn_pool_quota_probe_worker;
use crate::background::maintenance::spawn_pool_score_rebuild_worker;
use crate::background::maintenance::spawn_provider_checkin_worker;
use crate::background::maintenance::spawn_provider_quota_alert_worker;
use crate::background::maintenance::spawn_proxy_node_metrics_cleanup_worker;
use crate::background::maintenance::spawn_proxy_node_stale_cleanup_worker;
use crate::background::maintenance::spawn_proxy_upgrade_rollout_worker;
use crate::background::maintenance::spawn_request_candidate_cleanup_worker;
use crate::background::maintenance::spawn_stats_aggregation_worker;
use crate::background::maintenance::spawn_stats_hourly_aggregation_worker;
use crate::background::maintenance::spawn_usage_cleanup_worker;
use crate::background::maintenance::spawn_usage_counter_flush_worker;
use crate::background::maintenance::spawn_wallet_daily_usage_aggregation_worker;
use crate::providers::cli_client_profile::{
    spawn_worker as spawn_cli_client_profile_worker, CLI_PROFILES,
};
use crate::providers::model_fetch::spawn_model_fetch_worker;
use crate::usage;
use aether_runtime_state::RuntimeQueueStore;
use std::sync::Arc;
use std::time::Duration;

impl AppState {
    pub(super) fn background_worker_state(&self) -> Self {
        let mut state = self.clone();
        state.data = self.background_data.clone();
        state
    }

    pub async fn shutdown_usage_runtime(
        &self,
        timeout: Duration,
    ) -> Result<(), aether_data_contracts::DataLayerError> {
        tokio::time::timeout(timeout, async {
            let local_queue = self.runtime_state.is_memory().then(|| {
                let queue: Arc<dyn RuntimeQueueStore> = self.runtime_state.clone();
                queue
            });
            self.usage_runtime
                .shutdown_with_local_queue(timeout, local_queue)
                .await?;
            while self
                .request_candidate_queue
                .as_ref()
                .is_some_and(|queue| queue.pending_writes() != 0)
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Ok(())
        })
        .await
        .map_err(|_| {
            aether_data_contracts::DataLayerError::TimedOut(
                "gateway usage or candidate persistence did not drain before shutdown deadline"
                    .to_string(),
            )
        })?
    }

    pub fn spawn_background_tasks(&self) -> crate::background::task_runtime::TaskSupervisor {
        let background_state = self.background_worker_state();
        let mut supervisor = crate::background::task_runtime::TaskSupervisor::with_metrics(
            self.task_supervisor_metrics.clone(),
        );
        let record_boot = |task_key: &'static str| {
            if !background_state.has_background_task_data_writer() {
                return;
            }
            let Some(definition) = crate::background::task_runtime::task_definition(task_key)
            else {
                return;
            };
            std::mem::drop(crate::background::task_runtime::spawn_record_worker_boot(
                background_state.clone(),
                task_key,
                crate::background::task_runtime::background_task_kind(definition.kind),
                definition.trigger,
            ));
        };

        if let Some(handle) = self
            .usage_runtime
            .spawn_worker_supervisor(background_state.data.clone())
        {
            supervisor.supervise_handle(
                crate::background::task_runtime::TASK_KEY_USAGE_QUEUE_WORKER,
                handle,
            );
            record_boot(crate::background::task_runtime::TASK_KEY_USAGE_QUEUE_WORKER);
        }

        if let Some(handle) = spawn_fixed_provider_reconciliation_task(background_state.clone()) {
            // This is a bounded startup reconciliation, not a long-running worker. Dropping a
            // Tokio JoinHandle detaches it; supervising it as a worker would incorrectly count
            // its successful completion as an unexpected background-task exit.
            std::mem::drop(handle);
        }

        let mut supervise_worker =
            |task_key: &'static str, handle: Option<tokio::task::JoinHandle<()>>| {
                if let Some(handle) = handle {
                    supervisor.supervise_handle(task_key, handle);
                    record_boot(task_key);
                }
            };

        supervise_worker(
            crate::background::task_runtime::TASK_KEY_USAGE_COUNTER_FLUSH,
            spawn_usage_counter_flush_worker(
                background_state.clone(),
                self.usage_counter_flush_metrics.clone(),
            ),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_PROVIDER_QUOTA_RESET,
            crate::providers::quota::spawn_provider_quota_reset_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_AUDIT_CLEANUP,
            spawn_audit_cleanup_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_DB_MAINTENANCE,
            spawn_db_maintenance_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_WALLET_DAILY_USAGE_AGG,
            spawn_wallet_daily_usage_aggregation_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_STATS_DAILY_AGG,
            spawn_stats_aggregation_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_USAGE_CLEANUP,
            spawn_usage_cleanup_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_POOL_MONITOR,
            spawn_pool_monitor_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_ACCOUNT_SELF_CHECK,
            spawn_account_self_check_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_POOL_SCORE_REBUILD,
            spawn_pool_score_rebuild_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_POOL_QUOTA_PROBE,
            spawn_pool_quota_probe_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_STATS_HOURLY_AGG,
            spawn_stats_hourly_aggregation_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_PENDING_CLEANUP,
            spawn_pending_cleanup_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_PROXY_NODE_STALE_CLEANUP,
            spawn_proxy_node_stale_cleanup_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_PROXY_NODE_METRICS_CLEANUP,
            spawn_proxy_node_metrics_cleanup_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_PROXY_UPGRADE_ROLLOUT,
            spawn_proxy_upgrade_rollout_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_PROVIDER_CHECKIN,
            spawn_provider_checkin_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_PROVIDER_QUOTA_ALERT,
            spawn_provider_quota_alert_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_OAUTH_TOKEN_REFRESH,
            spawn_oauth_token_refresh_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_REQUEST_CANDIDATE_CLEANUP,
            spawn_request_candidate_cleanup_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_GEMINI_FILES_CLEANUP,
            spawn_gemini_file_mapping_cleanup_worker(background_state.clone()),
        );
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_MODEL_FETCH_WORKER,
            spawn_model_fetch_worker(background_state.clone()),
        );
        for spec in CLI_PROFILES {
            supervise_worker(
                spec.task_key(),
                Some(spawn_cli_client_profile_worker(
                    spec,
                    background_state.clone(),
                )),
            );
        }
        supervise_worker(
            crate::background::task_runtime::TASK_KEY_VIDEO_TASK_POLLER,
            spawn_video_task_poller(background_state.clone()),
        );
        supervise_worker(
            crate::infrastructure::backup::worker::S3_BACKUP_WORKER_TASK_KEY,
            crate::infrastructure::backup::worker::spawn_s3_backup_worker(background_state.clone()),
        );

        supervisor
    }
}
