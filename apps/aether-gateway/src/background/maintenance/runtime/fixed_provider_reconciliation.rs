use std::time::Duration;

use tracing::warn;

use crate::api::admin_api::{reconcile_admin_fixed_provider_template_endpoints, AdminAppState};
use crate::background::task_runtime::{
    spawn_fire_and_forget, task_definition, TASK_KEY_FIXED_PROVIDER_RECONCILIATION,
};
use crate::{AppState, GatewayError};

const FIXED_PROVIDER_RECONCILIATION_LOCK_KEY: &str =
    "task_runtime:lock:maintenance.provider.fixed_template.reconcile";
const FIXED_PROVIDER_RECONCILIATION_LOCK_TTL: Duration = Duration::from_secs(10 * 60);
const FIXED_PROVIDER_RECONCILIATION_RETRY_DELAY: Duration = Duration::from_secs(2);

pub(crate) async fn perform_fixed_provider_reconciliation_once(
    state: &AppState,
) -> Result<bool, GatewayError> {
    if !state.has_provider_catalog_data_reader() || !state.has_provider_catalog_data_writer() {
        return Ok(false);
    }

    let Some(lock) = state
        .runtime_state
        .lock_try_acquire(
            FIXED_PROVIDER_RECONCILIATION_LOCK_KEY,
            state.tunnel.local_instance_id(),
            FIXED_PROVIDER_RECONCILIATION_LOCK_TTL,
        )
        .await
        .map_err(|error| GatewayError::Internal(error.to_string()))?
    else {
        return Ok(false);
    };

    let result = reconcile_fixed_provider_templates(state).await;
    if let Err(error) = state.runtime_state.lock_release(&lock).await {
        warn!(
            event_name = "fixed_provider_reconciliation_lock_release_failed",
            log_type = "ops",
            error = ?error,
            "gateway fixed provider reconciliation lock release failed"
        );
    }
    result.map(|()| true)
}

async fn reconcile_fixed_provider_templates(state: &AppState) -> Result<(), GatewayError> {
    let providers = state.list_provider_catalog_providers(false).await?;
    let admin_state = AdminAppState::new(state);
    let mut failures = Vec::new();
    for provider in &providers {
        if admin_state
            .fixed_provider_template(&provider.provider_type)
            .is_none()
        {
            continue;
        }
        if let Err(error) =
            reconcile_admin_fixed_provider_template_endpoints(&admin_state, provider).await
        {
            failures.push(format!(
                "provider {} endpoint reconciliation failed: {error:?}",
                provider.id,
            ));
            continue;
        }
    }
    if !failures.is_empty() {
        return Err(GatewayError::Internal(failures.join("; ")));
    }
    Ok(())
}

async fn perform_fixed_provider_reconciliation_with_retry(state: &AppState) {
    let max_attempts = task_definition(TASK_KEY_FIXED_PROVIDER_RECONCILIATION)
        .map(|definition| definition.retry_policy.max_attempts)
        .unwrap_or(1)
        .max(1);
    for attempt in 1..=max_attempts {
        match perform_fixed_provider_reconciliation_once(state).await {
            Ok(_) => return,
            Err(error) if attempt < max_attempts => {
                warn!(
                    event_name = "fixed_provider_reconciliation_retrying",
                    log_type = "ops",
                    attempt,
                    max_attempts,
                    error = ?error,
                    "gateway fixed provider reconciliation will retry"
                );
                tokio::time::sleep(FIXED_PROVIDER_RECONCILIATION_RETRY_DELAY).await;
            }
            Err(error) => {
                warn!(
                    event_name = "fixed_provider_reconciliation_failed",
                    log_type = "ops",
                    attempt,
                    max_attempts,
                    error = ?error,
                    "gateway fixed provider reconciliation failed"
                );
                return;
            }
        }
    }
}

pub(crate) fn spawn_fixed_provider_reconciliation_task(
    state: AppState,
) -> Option<tokio::task::JoinHandle<()>> {
    if !state.has_provider_catalog_data_reader() || !state.has_provider_catalog_data_writer() {
        return None;
    }

    Some(spawn_fire_and_forget(
        TASK_KEY_FIXED_PROVIDER_RECONCILIATION,
        async move {
            perform_fixed_provider_reconciliation_with_retry(&state).await;
        },
    ))
}

#[cfg(test)]
mod tests;
