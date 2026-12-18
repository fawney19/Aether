//! Attach execution observations to scheduling permits at the gateway boundary.
use crate::observability::execution_activity::ExecutionActivityGuard;
use crate::{AppState, GatewayError};
use aether_contracts::ExecutionPlan;
use aether_runtime_state::RuntimeSemaphoreError;
use aether_scheduling_runtime::demand::{
    acquire_provider_pool_in_flight_guard_with_key_limit, PoolPermit,
};

pub(crate) enum ProviderPoolInFlightAdmission {
    Acquired(Option<ProviderPoolInFlightGuard>),
    Saturated { limit: usize },
}

pub(crate) struct ProviderPoolInFlightGuard {
    observed_activity: Option<ExecutionActivityGuard>,
    permit: Option<PoolPermit>,
}

impl ProviderPoolInFlightGuard {
    fn observe_execution(guard: Option<Self>, activity: ExecutionActivityGuard) -> Self {
        // Execution is observable even when demand tracking is off.
        Self {
            observed_activity: Some(activity),
            permit: guard.and_then(|guard| guard.permit),
        }
    }

    pub(crate) async fn release(mut self) {
        self.release_inner().await;
    }

    async fn release_inner(&mut self) {
        // Stop observing before asynchronous permit cleanup can block.
        self.observed_activity.take();
        if let Some(permit) = self.permit.take() {
            permit.release().await;
        }
    }
}

pub(crate) async fn acquire_provider_pool_execution_guard(
    state: &AppState,
    plan: &ExecutionPlan,
    report_context: Option<&serde_json::Value>,
) -> Result<ProviderPoolInFlightAdmission, GatewayError> {
    let admission = acquire_provider_pool_execution_guard_unobserved(state, plan).await?;
    let ProviderPoolInFlightAdmission::Acquired(guard) = admission else {
        return Ok(admission);
    };
    let requested_model = report_context
        .and_then(|context| context.get("model"))
        .and_then(serde_json::Value::as_str);
    let observation_id = execution_observation_request_id(&plan.request_id, report_context);
    let activity = state.execution_activity.begin(
        observation_id.as_ref(),
        &plan.provider_id,
        plan.provider_name.as_deref(),
        requested_model,
    );
    Ok(ProviderPoolInFlightAdmission::Acquired(Some(
        ProviderPoolInFlightGuard::observe_execution(guard, activity),
    )))
}

fn execution_observation_request_id<'a>(
    request_id: &'a str,
    report_context: Option<&serde_json::Value>,
) -> std::borrow::Cow<'a, str> {
    // Transparent Responses retries have distinct audit request IDs, but share
    // one server-issued logical turn ID. Count that client request once.
    report_context
        .and_then(|context| context.get("websocket_logical_turn_id"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| std::borrow::Cow::Owned(format!("ws:{value}")))
        .unwrap_or(std::borrow::Cow::Borrowed(request_id))
}

/// Long-lived audio/live sockets use the same capacity permits, but are not
/// individual requests and must not contribute to per-request RPM/concurrency.
pub(crate) async fn acquire_provider_pool_execution_guard_unobserved(
    state: &AppState,
    plan: &ExecutionPlan,
) -> Result<ProviderPoolInFlightAdmission, GatewayError> {
    let concurrent_limit = state
        .read_provider_catalog_keys_by_ids(std::slice::from_ref(&plan.key_id))
        .await?
        .into_iter()
        .find(|key| key.id == plan.key_id)
        .and_then(|key| key.concurrent_limit)
        .filter(|limit| *limit > 0)
        .and_then(|limit| usize::try_from(limit).ok());
    match acquire_provider_pool_in_flight_guard_with_key_limit(
        state.runtime_state.clone(),
        &plan.provider_id,
        &plan.request_id,
        plan.candidate_id.as_deref(),
        &plan.key_id,
        concurrent_limit,
    )
    .await
    {
        Ok(permit) => Ok(ProviderPoolInFlightAdmission::Acquired(permit.map(
            |permit| ProviderPoolInFlightGuard {
                observed_activity: None,
                permit: Some(permit),
            },
        ))),
        Err(RuntimeSemaphoreError::Saturated { limit, .. }) => {
            Ok(ProviderPoolInFlightAdmission::Saturated { limit })
        }
        Err(error) => Err(GatewayError::Internal(error.to_string())),
    }
}

#[cfg(test)]
mod tests;
