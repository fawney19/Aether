use std::time::Duration;

use tracing::warn;

use crate::data::GatewayDataState;
use crate::AppState;

const QUOTA_RESET_INTERVAL: Duration = Duration::from_secs(60 * 60);

pub(crate) async fn reset_due_provider_quotas_once(
    data: &GatewayDataState,
) -> Result<usize, aether_data_runtime::DataLayerError> {
    let now_unix_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    data.reset_due_provider_quotas(now_unix_secs).await
}

pub(crate) fn spawn_provider_quota_reset_worker(
    app: AppState,
) -> Option<tokio::task::JoinHandle<()>> {
    if !app.data.has_provider_quota_writer() {
        return None;
    }

    Some(crate::background::task_runtime::spawn_singleton_worker(
        app,
        crate::background::task_runtime::TASK_KEY_PROVIDER_QUOTA_RESET,
        |app| async move {
            let data = app.data;
            if let Err(err) = reset_due_provider_quotas_once(&data).await {
                warn!(error = %err, "gateway provider quota reset startup failed");
            }
            let mut interval = tokio::time::interval(QUOTA_RESET_INTERVAL);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            interval.tick().await;
            loop {
                interval.tick().await;
                if let Err(err) = reset_due_provider_quotas_once(&data).await {
                    warn!(error = %err, "gateway provider quota reset tick failed");
                }
            }
        },
    ))
}

#[cfg(test)]
mod tests;
