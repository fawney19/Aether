//! Record pending, streaming and terminal events through the runtime API.

use super::capture::prepare_event_capture_memory;
use super::ordered::OrderedLifecycleCompletion;
use super::submission::{
    LifecycleSubmissionBarrierItem, LifecycleSubmissionJob, LifecycleSubmissionPayload,
};
use super::terminal_limits::{TerminalSubmissionPendingGuard, TerminalSubmissionPermit};
use super::terminal_seed::LifecycleTerminalUsageSeed;
use super::{
    now_unix_ms, now_unix_secs, should_log_usage_retry_counter, TerminalPersistenceOutcome,
    UsageBillingEventEnricher, UsageRuntime, UsageRuntimeAccess,
};
use crate::{
    LifecycleUsageSeed, StreamTerminalUsagePayloadSeed, SyncTerminalUsagePayloadSeed,
    TerminalUsageContextSeed, UsageEvent,
};
use aether_contracts::ExecutionTelemetry;
use aether_data_contracts::DataLayerError;
use std::sync::Arc;
use tracing::warn;

impl UsageRuntime {
    pub fn record_pending<T>(&self, data: &T, seed: LifecycleUsageSeed)
    where
        T: UsageRuntimeAccess + Clone + 'static,
    {
        if !self.is_enabled() {
            return;
        }
        let request_id = seed.request_id.clone();
        self.lifecycle_submission
            .dispatch(Box::new(LifecycleSubmissionJob {
                runtime: self.clone(),
                data: T::clone(data),
                request_id,
                payload: LifecycleSubmissionPayload::Pending {
                    seed,
                    observed_at_unix_secs: now_unix_secs(),
                },
            }));
    }

    pub async fn record_pending_direct<T>(&self, data: &T, seed: LifecycleUsageSeed)
    where
        T: UsageRuntimeAccess + Clone + 'static,
    {
        if !self.is_enabled() {
            return;
        }
        // Keep the direct API non-blocking as well. The ordered dispatcher builds the lightweight
        // pending event off the response task and commits it before this request's streaming item.
        self.record_pending(data, seed);
    }

    pub fn record_stream_started<T>(
        &self,
        data: &T,
        seed: &LifecycleUsageSeed,
        status_code: u16,
        telemetry: Option<&ExecutionTelemetry>,
    ) where
        T: UsageRuntimeAccess + Clone + 'static,
    {
        if !self.is_enabled() {
            return;
        }
        let seed = seed.clone();
        let telemetry = telemetry.cloned();
        let request_id = seed.request_id.clone();
        self.lifecycle_submission
            .dispatch(Box::new(LifecycleSubmissionJob {
                runtime: self.clone(),
                data: T::clone(data),
                request_id,
                payload: LifecycleSubmissionPayload::Streaming {
                    seed,
                    status_code,
                    telemetry,
                    observed_at_unix_secs: now_unix_secs(),
                },
            }));
    }

    pub(super) async fn dispatch_terminal<T>(
        &self,
        data: &T,
        mut event: UsageEvent,
        direct: bool,
        completion: Option<tokio::sync::oneshot::Sender<()>>,
    ) where
        T: UsageRuntimeAccess + Clone + 'static,
    {
        prepare_event_capture_memory(
            &mut event,
            crate::event_capture_budget::shared_capture_memory_budget(),
        );
        let request_id = event.request_id.clone();
        self.lifecycle_submission
            .dispatch_terminal(Box::new(LifecycleSubmissionJob {
                runtime: self.clone(),
                data: T::clone(data),
                request_id,
                payload: LifecycleSubmissionPayload::Terminal {
                    event,
                    direct,
                    completion,
                },
            }))
            .await;
    }

    pub(super) async fn dispatch_terminal_seed<T>(
        &self,
        data: &T,
        request_id: String,
        seed: LifecycleTerminalUsageSeed,
    ) where
        T: UsageRuntimeAccess + Clone + 'static,
    {
        let observed_at_unix_ms = now_unix_ms();
        let seed = seed
            .prepare_capture_memory(crate::event_capture_budget::shared_capture_memory_budget());
        self.lifecycle_submission
            .dispatch_terminal(Box::new(LifecycleSubmissionJob {
                runtime: self.clone(),
                data: T::clone(data),
                request_id,
                payload: LifecycleSubmissionPayload::TerminalSeed {
                    seed,
                    observed_at_unix_ms,
                },
            }))
            .await;
    }

    async fn await_lifecycle_submission_turn(
        &self,
        request_id: &str,
    ) -> Option<OrderedLifecycleCompletion> {
        let (completion, completed) = tokio::sync::oneshot::channel();
        let accepted = self
            .lifecycle_submission
            .dispatch_terminal(Box::new(LifecycleSubmissionBarrierItem {
                request_id: request_id.to_string(),
                ordered_lifecycle: Arc::clone(&self.ordered_lifecycle),
                completion,
            }))
            .await;
        if !accepted {
            return None;
        }
        match completed.await {
            Ok(ordered_completion) => Some(ordered_completion),
            Err(_) => {
                warn!(
                    event_name = "usage_lifecycle_barrier_completion_dropped",
                    log_type = "ops",
                    request_id,
                    fallback = "continue_direct_terminal",
                    "usage lifecycle barrier completion was dropped before success"
                );
                None
            }
        }
    }

    pub async fn record_stream_started_direct<T>(
        &self,
        data: &T,
        seed: &LifecycleUsageSeed,
        status_code: u16,
        telemetry: Option<&ExecutionTelemetry>,
    ) where
        T: UsageRuntimeAccess + Clone + 'static,
    {
        if !self.is_enabled() {
            return;
        }
        // Match `record_stream_started`: the caller must not wait for event construction or DB I/O.
        self.record_stream_started(data, seed, status_code, telemetry);
    }

    pub fn record_sync_active_immediate_async<T>(&self, data: &T, seed: LifecycleUsageSeed)
    where
        T: UsageRuntimeAccess + Clone + 'static,
    {
        if !self.is_enabled() {
            return;
        }
        let request_id = seed.request_id.clone();
        self.lifecycle_submission
            .dispatch(Box::new(LifecycleSubmissionJob {
                runtime: self.clone(),
                data: T::clone(data),
                request_id,
                payload: LifecycleSubmissionPayload::Active {
                    seed,
                    observed_at_unix_secs: now_unix_secs(),
                },
            }));
    }

    pub fn record_stream_started_immediate_async<T>(
        &self,
        data: &T,
        seed: LifecycleUsageSeed,
        status_code: u16,
        telemetry: Option<ExecutionTelemetry>,
    ) where
        T: UsageRuntimeAccess + Clone + 'static,
    {
        if !self.is_enabled() {
            return;
        }
        self.record_stream_started(data, &seed, status_code, telemetry.as_ref());
    }

    async fn begin_terminal_submission(
        &self,
        request_id: &str,
    ) -> Option<TerminalSubmissionPermit> {
        let permit = self.terminal_submission_state.acquire().await;
        self.report_terminal_submission_rejection(request_id, permit.is_none());
        permit
    }

    pub(super) async fn begin_registered_terminal_submission(
        &self,
        request_id: &str,
        pending_guard: TerminalSubmissionPendingGuard,
    ) -> Option<TerminalSubmissionPermit> {
        let permit = self
            .terminal_submission_state
            .acquire_registered(pending_guard)
            .await;
        self.report_terminal_submission_rejection(request_id, permit.is_none());
        permit
    }

    fn report_terminal_submission_rejection(&self, request_id: &str, rejected: bool) {
        if !rejected {
            return;
        }
        let rejected_total = self.terminal_submission_state.rejected_total();
        if should_log_usage_retry_counter(rejected_total) {
            warn!(
                event_name = "usage_terminal_submission_rejected",
                log_type = "event",
                request_id,
                submission_limit = self.terminal_submission_state.limit(),
                rejected_total,
                fallback = "drop",
                "usage runtime terminal submission admission closed"
            );
        }
    }

    pub async fn record_sync_terminal<T>(
        &self,
        data: &T,
        context_seed: TerminalUsageContextSeed,
        payload_seed: SyncTerminalUsagePayloadSeed,
    ) where
        T: UsageRuntimeAccess + Clone + 'static,
    {
        if !self.is_enabled() {
            return;
        }
        let request_id = context_seed.request_id.clone();
        self.dispatch_terminal_seed(
            data,
            request_id,
            LifecycleTerminalUsageSeed::Sync {
                context: context_seed,
                payload: payload_seed,
                capture: None,
            },
        )
        .await;
    }

    pub async fn record_stream_terminal<T>(
        &self,
        data: &T,
        context_seed: TerminalUsageContextSeed,
        payload_seed: StreamTerminalUsagePayloadSeed,
        cancelled: bool,
    ) where
        T: UsageRuntimeAccess + Clone + 'static,
    {
        if !self.is_enabled() {
            return;
        }
        let request_id = context_seed.request_id.clone();
        self.dispatch_terminal_seed(
            data,
            request_id,
            LifecycleTerminalUsageSeed::Stream {
                context: context_seed,
                payload: payload_seed,
                cancelled,
                capture: None,
            },
        )
        .await;
    }

    pub async fn submit_terminal_event<T>(&self, data: &T, event: UsageEvent)
    where
        T: UsageRuntimeAccess + Clone + 'static,
    {
        if !self.is_enabled() {
            return;
        }
        self.dispatch_terminal(data, event, false, None).await;
    }

    pub async fn record_terminal_event<T>(&self, data: &T, mut event: UsageEvent)
    where
        T: UsageRuntimeAccess,
    {
        if !self.is_enabled() || self.lifecycle_submission.state.admission.is_closed() {
            return;
        }
        prepare_event_capture_memory(
            &mut event,
            crate::event_capture_budget::shared_capture_memory_budget(),
        );
        let ordered_completion = self
            .await_lifecycle_submission_turn(&event.request_id)
            .await;
        let Some(_submission_permit) = self.begin_terminal_submission(&event.request_id).await
        else {
            return;
        };
        self.apply_body_capture_policy_from_data(data, &mut event)
            .await;
        let persistence_outcome = self.enqueue_or_write_terminal(data, event).await;
        if persistence_outcome != TerminalPersistenceOutcome::Failed {
            if let Some(completion) = ordered_completion {
                completion.complete();
            }
        }
    }

    pub async fn record_terminal_event_direct<T>(&self, data: &T, mut event: UsageEvent)
    where
        T: UsageRuntimeAccess,
    {
        if !self.is_enabled() || self.lifecycle_submission.state.admission.is_closed() {
            return;
        }
        prepare_event_capture_memory(
            &mut event,
            crate::event_capture_budget::shared_capture_memory_budget(),
        );
        let ordered_completion = self
            .await_lifecycle_submission_turn(&event.request_id)
            .await;
        let Some(_submission_permit) = self.begin_terminal_submission(&event.request_id).await
        else {
            return;
        };
        self.apply_body_capture_policy_from_data(data, &mut event)
            .await;
        if enrich_terminal_event(data, &mut event).await.is_err() {
            return;
        }
        let request_id = event.request_id.clone();
        if self.write_event_direct(data, &event).await {
            self.lifecycle_coalescer
                .cancel_delayed_for_queued_terminal(&request_id)
                .await;
            if let Some(completion) = ordered_completion {
                completion.complete();
            }
        }
    }
}

pub(super) async fn enrich_terminal_event<T>(
    data: &T,
    event: &mut UsageEvent,
) -> Result<(), DataLayerError>
where
    T: UsageBillingEventEnricher + Send + Sync,
{
    if let Err(err) = data.enrich_usage_event(event).await {
        warn!(
            event_name = "usage_terminal_billing_enrichment_failed",
            log_type = "event",
            request_id = %event.request_id,
            error = %err,
            "usage runtime failed to enrich terminal usage event with billing"
        );
        return Err(err);
    }
    Ok(())
}
