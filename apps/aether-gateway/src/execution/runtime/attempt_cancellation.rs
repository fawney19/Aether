//! Terminal settlement for a local stream attempt whose future is dropped
//! mid-flight.
//!
//! A local stream attempt writes its `usage` row and its `request_candidates`
//! slot as `pending` before it dispatches to the provider, then keeps running
//! inside the downstream request future. When the client disconnects, axum drops
//! that future: the remaining `.await`s never resume and nothing settles either
//! row. They stay `pending` until the maintenance sweeper rewrites them as a 504
//! timeout roughly ten minutes later, which loses the real outcome and the real
//! latency.
//!
//! The stream transport therefore keeps a guard alive across the window between
//! the `pending` write and terminal settlement, and settles the attempt from
//! `Drop` when that window is left by cancellation instead of by a terminal
//! state.

use std::sync::Arc;
use std::time::Instant;

use aether_contracts::ExecutionPlan;
use aether_data_contracts::repository::candidates::RequestCandidateStatus;
use aether_scheduling_selection::SchedulerRequestCandidateStatusUpdate;
use aether_usage_runtime::{
    build_usage_event_data_seed_describing_request_bodies, UsageEvent, UsageEventData,
    UsageEventType,
};
use serde_json::{json, Value};
use tracing::warn;

use crate::dispatch::candidates::runtime::{
    record_local_request_candidate_status_snapshot, LocalRequestCandidateStatusSnapshot,
};
use crate::execution::runtime::attempt_lifecycle::CLIENT_CANCELLED_STATUS_CODE;
use crate::execution::runtime::transport_failure::StreamCandidateWatchdogProgress;
use crate::infrastructure::clock::current_unix_ms as current_request_candidate_unix_ms;
use crate::observability::log_ids::short_request_id;
use crate::observability::request_diagnostics::{
    attach_request_diagnostics_to_report_context, current_request_diagnostics, RequestDiagnostics,
};
use crate::AppState;

fn elapsed_ms_since(started_at: Instant) -> u64 {
    started_at.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

/// The facts the guard needs to settle the attempt it is watching.
///
/// This is held for the whole attempt, so it is deliberately free of request
/// bodies. A request body can be megabytes, and holding one per in-flight
/// attempt would cost far more than the row it settles: the usage seed is built
/// with [`build_usage_event_data_seed_describing_request_bodies`], which derives
/// every capture state, body reference and derived request fact from the real
/// plan and report context but keeps neither body. The terminal write it
/// produces therefore preserves the capture the `pending` write recorded instead
/// of clearing it.
struct ArmedAttempt {
    request_id: String,
    candidate_id: Option<String>,
    candidate: Option<LocalRequestCandidateStatusSnapshot>,
    // Boxed: the guard lives inside the stream request future, which is already
    // very large, and `UsageEventData` is a wide struct.
    usage_seed: Option<Box<UsageEventData>>,
    request_diagnostics: Option<Arc<RequestDiagnostics>>,
    candidate_started_unix_ms: u64,
    candidate_started_at: Instant,
}

/// Settles an attempt as cancelled when its future is dropped before the
/// transport reaches a terminal state.
///
/// The guard is created disarmed and stays inert until [`Self::arm`] is called,
/// so an attempt that is dropped before it owns any `pending` row does not grow
/// a settlement row it never had. The owner disarms it as soon as the attempt
/// completes, whichever way it completes: from that point terminal settlement
/// belongs to the transport (for streams, to the stream finalizer that lives in
/// the response body), and the guard must not write a second terminal state.
///
/// A stream candidate also runs under a first-byte watchdog that drops the
/// attempt future when it gives up. That drop is not a client disconnect and the
/// watchdog settles the attempt itself, so the guard stands down for it.
pub(crate) struct AttemptCancellationGuard {
    state: AppState,
    error_type: &'static str,
    error_message: &'static str,
    watchdog: Option<Arc<StreamCandidateWatchdogProgress>>,
    armed: Option<ArmedAttempt>,
}

impl AttemptCancellationGuard {
    pub(crate) fn disarmed(
        state: &AppState,
        error_type: &'static str,
        error_message: &'static str,
    ) -> Self {
        Self {
            state: state.clone(),
            error_type,
            error_message,
            watchdog: StreamCandidateWatchdogProgress::current(),
            armed: None,
        }
    }

    /// Takes ownership of the attempt's settlement until it is disarmed.
    pub(crate) fn arm(
        &mut self,
        plan: &ExecutionPlan,
        report_context: Option<&Value>,
        candidate: Option<&LocalRequestCandidateStatusSnapshot>,
        candidate_started_unix_ms: u64,
        candidate_started_at: Instant,
    ) {
        let usage_seed = self.state.usage_runtime.is_enabled().then(|| {
            Box::new(build_usage_event_data_seed_describing_request_bodies(
                plan,
                report_context,
            ))
        });
        self.armed = Some(ArmedAttempt {
            request_id: plan.request_id.clone(),
            candidate_id: plan.candidate_id.clone(),
            candidate: candidate.cloned(),
            usage_seed,
            request_diagnostics: current_request_diagnostics(),
            candidate_started_unix_ms,
            candidate_started_at,
        });
    }

    pub(crate) fn disarm(&mut self) {
        self.armed = None;
    }
}

/// Writes the candidate terminal row and the terminal usage event for an attempt
/// that never reached its own terminal path.
async fn settle_cancelled_attempt(
    state: AppState,
    armed: ArmedAttempt,
    error_type: &'static str,
    error_message: &'static str,
) {
    let ArmedAttempt {
        request_id,
        candidate_id: _,
        candidate,
        usage_seed,
        request_diagnostics,
        candidate_started_unix_ms,
        candidate_started_at,
    } = armed;
    let terminal_unix_ms = current_request_candidate_unix_ms();
    let latency_ms = elapsed_ms_since(candidate_started_at);

    if let Some(candidate) = candidate.as_ref() {
        record_local_request_candidate_status_snapshot(
            &state,
            candidate,
            SchedulerRequestCandidateStatusUpdate {
                status: RequestCandidateStatus::Cancelled,
                status_code: Some(CLIENT_CANCELLED_STATUS_CODE),
                error_type: Some(error_type.to_string()),
                error_message: Some(error_message.to_string()),
                latency_ms: Some(latency_ms),
                started_at_unix_ms: Some(candidate_started_unix_ms),
                finished_at_unix_ms: Some(terminal_unix_ms),
            },
        )
        .await;
    }

    let Some(usage_data) = usage_seed else {
        return;
    };
    let mut usage_data = *usage_data;
    // The seed was built when the attempt was armed, so it predates the
    // diagnostics it should carry. Attaching them to the seed's metadata is the
    // same write the report context would have carried into a seed built here:
    // both land the same keys in the same object.
    usage_data.request_metadata = attach_request_diagnostics_to_report_context(
        usage_data.request_metadata.take(),
        request_diagnostics.as_ref(),
    );
    usage_data.request_metadata = crate::usage::reporting::failure::with_analytics_failure(
        usage_data.request_metadata.as_ref(),
        "unknown",
        "finalize",
        "request_task_cancelled",
    );
    usage_data.status_code = Some(CLIENT_CANCELLED_STATUS_CODE);
    usage_data.error_message = Some(error_message.to_string());
    usage_data.error_category = Some("cancelled".to_string());
    usage_data.response_time_ms = Some(latency_ms);
    let error_body = json!({
        "error": {
            "type": error_type,
            "message": error_message,
            "code": CLIENT_CANCELLED_STATUS_CODE
        }
    });
    usage_data.response_headers = Some(json!({"content-type": "application/json"}));
    usage_data.response_body = Some(error_body.clone());
    usage_data.client_response_headers = Some(json!({"content-type": "application/json"}));
    usage_data.client_response_body = Some(error_body);

    state
        .usage_runtime
        .record_terminal_event_direct(
            state.usage_lifecycle_data_state().as_ref(),
            UsageEvent::new(UsageEventType::Cancelled, request_id, usage_data),
        )
        .await;
}

impl Drop for AttemptCancellationGuard {
    fn drop(&mut self) {
        let Some(armed) = self.armed.take() else {
            return;
        };
        if self
            .watchdog
            .as_ref()
            .is_some_and(|watchdog| watchdog.abandoned())
        {
            return;
        }
        let state = self.state.clone();
        let error_type = self.error_type;
        let error_message = self.error_message;
        // `Drop` cannot await, and the settlement writes touch the database.
        // Hand them to the runtime so they survive the dropped request future.
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            warn!(
                event_name = "local_attempt_cancellation_guard_no_runtime",
                log_type = "ops",
                request_id = %short_request_id(armed.request_id.as_str()),
                candidate_id = ?armed.candidate_id,
                error_type,
                "gateway could not settle dropped local attempt because no Tokio runtime is available"
            );
            return;
        };
        let usage_producer = state.usage_runtime.track_producer();
        handle.spawn(async move {
            let _usage_producer = usage_producer;
            settle_cancelled_attempt(state, armed, error_type, error_message).await;
        });
    }
}

#[cfg(test)]
mod tests;
