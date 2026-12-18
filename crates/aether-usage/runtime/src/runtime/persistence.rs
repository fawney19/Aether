//! Choose between queue submission, retry and direct persistence.

use super::delay::{DeferredEnqueueFallback, LIFECYCLE_ENQUEUE_CIRCUIT_OPEN_MS};
use super::ordered::ORDERED_INTERMEDIATE_RETRIES_BEFORE_DEGRADE;
use super::recording::enrich_terminal_event;
use super::retry::usage_enqueue_retry_delay;
use super::{
    catch_usage_writer_panic, now_unix_ms, should_log_usage_retry_counter,
    TerminalPersistenceOutcome, UsageRuntime, UsageRuntimeAccess,
};
use crate::queue::is_permanent_enqueue_error;
use crate::settlement::settle_usage_after_upsert;
use crate::{build_upsert_usage_record_from_event, UsageEvent, UsageQueue};
use aether_data_contracts::DataLayerError;
use tracing::{info, warn};

impl UsageRuntime {
    pub(super) async fn enqueue_or_write_terminal<T>(
        &self,
        data: &T,
        event: UsageEvent,
    ) -> TerminalPersistenceOutcome
    where
        T: UsageRuntimeAccess,
    {
        let request_id = event.request_id.clone();
        let outcome = self
            .enqueue_or_write_event(data, event, "terminal", self.config.queue_terminal_events)
            .await;
        // A direct terminal fallback can race the already-dispatched first-byte
        // write. Keep the delayed-terminal marker used by the queue path so an
        // in-flight `pending -> streaming` transition is not cancelled before it
        // reaches the database.
        if matches!(
            outcome,
            TerminalPersistenceOutcome::PersistedDirectly | TerminalPersistenceOutcome::Queued
        ) {
            self.lifecycle_coalescer
                .cancel_delayed_for_queued_terminal(&request_id)
                .await;
        }
        outcome
    }

    pub(super) async fn enqueue_or_write_lifecycle<T>(&self, data: &T, event: UsageEvent)
    where
        T: UsageRuntimeAccess + Clone + 'static,
    {
        if self.config.queue_lifecycle_events {
            // Keep pre-first-byte churn debounced, but publish the observed first byte as a single
            // background queue event so the live usage row can enter `streaming` without
            // putting Redis or database I/O back on the response-body critical path.
            if event.event_type == crate::UsageEventType::Streaming
                && event.data.first_byte_time_ms.is_some()
            {
                self.enqueue_first_byte_lifecycle_event(data, event).await;
            } else {
                self.enqueue_lifecycle_event_with_config_delay(data, event)
                    .await;
            }
        } else {
            self.write_event_direct(data, &event).await;
        }
    }

    /// Persist a lifecycle phase before this request's later phase is executed.
    ///
    /// A Redis append is not a persistence barrier: a first-byte or terminal write can otherwise
    /// reach the database before the queued pending event is consumed. This ordered handoff runs
    /// on the usage runtime, so callers only enqueue a small seed and never wait on the database.
    pub(super) async fn persist_ordered_lifecycle_event<T>(
        &self,
        data: &T,
        event: &UsageEvent,
        phase: &'static str,
    ) -> bool
    where
        T: UsageRuntimeAccess,
    {
        let mut attempts = 0_u64;
        loop {
            let write_succeeded = if let Some(gate) = &self.worker_record_gate {
                let _permit = gate.acquire().await;
                self.write_event_direct(data, event).await
            } else {
                self.write_event_direct(data, event).await
            };
            if write_succeeded {
                if attempts > 0 {
                    info!(
                        event_name = "usage_pending_ordered_persistence_recovered",
                        log_type = "ops",
                        request_id = %event.request_id,
                        retry_attempts = attempts,
                        lifecycle_phase = phase,
                        "ordered lifecycle persistence recovered before the next transition"
                    );
                }
                return true;
            }

            attempts = attempts.saturating_add(1);
            if attempts >= ORDERED_INTERMEDIATE_RETRIES_BEFORE_DEGRADE {
                warn!(
                    event_name = "usage_ordered_lifecycle_persistence_degraded",
                    log_type = "ops",
                    request_id = %event.request_id,
                    lifecycle_phase = phase,
                    retry_attempts = attempts,
                    fallback = "drop_intermediate_only",
                    "ordered intermediate persistence exhausted its bounded retry budget"
                );
                return false;
            }
            let delay = usage_enqueue_retry_delay(&self.config, attempts);
            warn!(
                event_name = "usage_ordered_lifecycle_persistence_retry",
                log_type = "ops",
                request_id = %event.request_id,
                lifecycle_phase = phase,
                retry_attempt = attempts,
                retry_delay_ms = delay.as_millis() as u64,
                "ordered lifecycle persistence failed; keeping the request transition behind a retry"
            );
            tokio::time::sleep(delay).await;
        }
    }

    pub(super) async fn persist_ordered_terminal_event<T>(
        &self,
        data: &T,
        mut event: UsageEvent,
        direct: bool,
    ) -> TerminalPersistenceOutcome
    where
        T: UsageRuntimeAccess,
    {
        if !direct {
            // The normal queue path remains available for queue-only nodes and preserves the
            // existing terminal fallback policy. It executes only after earlier ordered phases.
            return self.enqueue_or_write_terminal(data, event).await;
        }

        if enrich_terminal_event(data, &mut event).await.is_err() {
            return TerminalPersistenceOutcome::Failed;
        }
        let request_id = event.request_id.clone();
        if self.write_event_direct(data, &event).await {
            self.lifecycle_coalescer
                .cancel_delayed_for_queued_terminal(&request_id)
                .await;
            TerminalPersistenceOutcome::PersistedDirectly
        } else {
            TerminalPersistenceOutcome::Failed
        }
    }
}

impl UsageRuntime {
    async fn enqueue_or_write_event<T>(
        &self,
        data: &T,
        mut event: UsageEvent,
        event_phase: &'static str,
        queue_enabled: bool,
    ) -> TerminalPersistenceOutcome
    where
        T: UsageRuntimeAccess,
    {
        if queue_enabled {
            if let Some(runner) = data.usage_worker_queue() {
                match UsageQueue::new(runner, self.config.clone()) {
                    Ok(queue) => {
                        if event_phase == "terminal" {
                            return self
                                .enqueue_terminal_event_or_fallback(data, queue, event)
                                .await;
                        }
                        match queue.enqueue(&event).await {
                            Ok(_) => return TerminalPersistenceOutcome::Queued,
                            Err(err) => {
                                return if self.enqueue_retry.schedule(
                                    queue,
                                    event,
                                    event_phase,
                                    err,
                                ) {
                                    TerminalPersistenceOutcome::BufferedForRetry
                                } else {
                                    TerminalPersistenceOutcome::Failed
                                };
                            }
                        }
                    }
                    Err(err) => {
                        warn!(
                            event_name = "usage_event_queue_init_failed",
                            log_type = "event",
                            event_phase,
                            usage_event_type = ?event.event_type,
                            request_id = %event.request_id,
                            fallback = "direct_write",
                            error = %err,
                            "usage runtime failed to build queue; falling back to direct write"
                        )
                    }
                }
            }
        }

        if event_phase == "terminal" && queue_enabled {
            let usage_event_type = event.event_type;
            let request_id = event.request_id.clone();
            let direct_write_succeeded = self
                .try_write_terminal_direct_fallback(data, &mut event, "bounded_local_enqueue_retry")
                .await;
            let deferred_fallback = if direct_write_succeeded {
                DeferredEnqueueFallback::DirectWrite
            } else {
                DeferredEnqueueFallback::Drop
            };
            self.terminal_enqueue_state.record_deferred(
                "usage_terminal_event_enqueue_deferred",
                "queue_unavailable",
                usage_event_type,
                &request_id,
                deferred_fallback,
            );
            return if direct_write_succeeded {
                TerminalPersistenceOutcome::PersistedDirectly
            } else {
                TerminalPersistenceOutcome::Failed
            };
        }
        if event_phase == "terminal" && enrich_terminal_event(data, &mut event).await.is_err() {
            return TerminalPersistenceOutcome::Failed;
        }
        if self.write_event_direct(data, &event).await {
            TerminalPersistenceOutcome::PersistedDirectly
        } else {
            TerminalPersistenceOutcome::Failed
        }
    }

    async fn enqueue_terminal_event_or_fallback<T>(
        &self,
        data: &T,
        queue: UsageQueue,
        mut event: UsageEvent,
    ) -> TerminalPersistenceOutcome
    where
        T: UsageRuntimeAccess,
    {
        let now_ms = now_unix_ms();
        if self.terminal_enqueue_state.is_circuit_open(now_ms) {
            return self
                .defer_terminal_event(
                    data,
                    queue,
                    event,
                    "circuit_open",
                    DataLayerError::TimedOut("terminal enqueue circuit is open".to_string()),
                )
                .await;
        }

        let Some(_guard) = self
            .terminal_enqueue_state
            .try_acquire_in_flight(self.config.terminal_enqueue_max_in_flight)
        else {
            return self
                .defer_terminal_event(
                    data,
                    queue,
                    event,
                    "in_flight_limit",
                    DataLayerError::TimedOut("terminal enqueue in-flight limit".to_string()),
                )
                .await;
        };

        let enqueue_result = match queue.encode_event(&event) {
            Ok(encoded) => {
                if encoded.diagnostics_omitted
                    && self
                        .try_write_terminal_direct_fallback(data, &mut event, "queue_wire_limit")
                        .await
                {
                    return TerminalPersistenceOutcome::PersistedDirectly;
                }
                queue.enqueue_encoded(encoded).await
            }
            Err(err) => Err(err),
        };
        if let Err(err) = enqueue_result {
            drop(_guard);
            if is_permanent_enqueue_error(&err) {
                return self
                    .defer_terminal_event(data, queue, event, "invalid_input", err)
                    .await;
            }
            self.terminal_enqueue_state
                .open_circuit(now_unix_ms().saturating_add(LIFECYCLE_ENQUEUE_CIRCUIT_OPEN_MS));
            let failures = self.terminal_enqueue_state.increment_failed_total();
            if should_log_usage_retry_counter(failures) {
                warn!(
                    event_name = "usage_terminal_event_enqueue_failed",
                    log_type = "event",
                    usage_event_type = ?event.event_type,
                    request_id = %event.request_id,
                    fallback = "direct_write_or_bounded_retry",
                    failure_total = failures,
                    circuit_open_ms = LIFECYCLE_ENQUEUE_CIRCUIT_OPEN_MS,
                    error = %err,
                    "usage runtime failed to enqueue terminal event; terminal enqueue circuit opened"
                );
            }
            return self
                .defer_terminal_event(data, queue, event, "primary_enqueue_failed", err)
                .await;
        }
        TerminalPersistenceOutcome::Queued
    }

    async fn defer_terminal_event<T>(
        &self,
        data: &T,
        queue: UsageQueue,
        mut event: UsageEvent,
        reason: &'static str,
        cause: DataLayerError,
    ) -> TerminalPersistenceOutcome
    where
        T: UsageRuntimeAccess,
    {
        let usage_event_type = event.event_type;
        let request_id = event.request_id.clone();
        let fallback = if is_permanent_enqueue_error(&cause) {
            "report_failure"
        } else {
            "bounded_local_enqueue_retry"
        };
        let direct_write_succeeded = self
            .try_write_terminal_direct_fallback(data, &mut event, fallback)
            .await;
        let (deferred_fallback, outcome) = if direct_write_succeeded {
            (
                DeferredEnqueueFallback::DirectWrite,
                TerminalPersistenceOutcome::PersistedDirectly,
            )
        } else if self.enqueue_retry.schedule(queue, event, "terminal", cause) {
            (
                DeferredEnqueueFallback::LocalRetry,
                TerminalPersistenceOutcome::BufferedForRetry,
            )
        } else {
            (
                DeferredEnqueueFallback::Drop,
                TerminalPersistenceOutcome::Failed,
            )
        };
        self.terminal_enqueue_state.record_deferred(
            "usage_terminal_event_enqueue_deferred",
            reason,
            usage_event_type,
            &request_id,
            deferred_fallback,
        );
        outcome
    }

    pub(super) async fn try_write_terminal_direct_fallback<T>(
        &self,
        data: &T,
        event: &mut UsageEvent,
        fallback: &'static str,
    ) -> bool
    where
        T: UsageRuntimeAccess,
    {
        if !data.has_usage_writer() || data.usage_worker_should_defer_for_database_pressure() {
            let rejected = self.terminal_direct_fallback_state.record_rejected();
            if should_log_usage_retry_counter(rejected) {
                warn!(
                    event_name = "usage_terminal_direct_fallback_rejected",
                    log_type = "event",
                    usage_event_type = ?event.event_type,
                    request_id = %event.request_id,
                    rejected_total = rejected,
                    fallback,
                    "usage runtime skipped terminal direct fallback because the writer is unavailable or under pressure"
                );
            }
            return false;
        }

        let _worker_record_permit = if let Some(gate) = self.worker_record_gate.as_ref() {
            let Some(permit) = gate.try_acquire() else {
                gate.record_deferred();
                let rejected = self.terminal_direct_fallback_state.record_rejected();
                if should_log_usage_retry_counter(rejected) {
                    warn!(
                        event_name = "usage_terminal_direct_fallback_worker_gate_saturated",
                        log_type = "event",
                        usage_event_type = ?event.event_type,
                        request_id = %event.request_id,
                        worker_record_limit = gate.limit(),
                        rejected_total = rejected,
                        fallback,
                        "usage runtime terminal direct fallback was rejected by the shared database concurrency gate"
                    );
                }
                return false;
            };
            Some(permit)
        } else {
            None
        };

        let Some(_permit) = self.terminal_direct_fallback_state.try_acquire() else {
            let rejected = self.terminal_direct_fallback_state.rejected_total();
            if should_log_usage_retry_counter(rejected) {
                warn!(
                    event_name = "usage_terminal_direct_fallback_saturated",
                    log_type = "event",
                    usage_event_type = ?event.event_type,
                    request_id = %event.request_id,
                    fallback_limit = self.terminal_direct_fallback_state.limit(),
                    rejected_total = rejected,
                    fallback,
                    "usage runtime terminal direct fallback is saturated"
                );
            }
            return false;
        };

        let write_succeeded = if let Err(err) = data.enrich_usage_event(event).await {
            warn!(
                event_name = "usage_terminal_direct_fallback_enrichment_failed",
                log_type = "event",
                usage_event_type = ?event.event_type,
                request_id = %event.request_id,
                error = %err,
                fallback,
                "usage runtime could not enrich terminal event for direct fallback"
            );
            false
        } else {
            self.write_event_direct(data, event).await
        };
        if write_succeeded {
            let succeeded = self.terminal_direct_fallback_state.record_succeeded();
            if should_log_usage_retry_counter(succeeded) {
                info!(
                    event_name = "usage_terminal_direct_fallback_succeeded",
                    log_type = "event",
                    usage_event_type = ?event.event_type,
                    request_id = %event.request_id,
                    succeeded_total = succeeded,
                    "usage runtime persisted terminal event through bounded direct fallback"
                );
            }
            true
        } else {
            let failed = self.terminal_direct_fallback_state.record_failed();
            if should_log_usage_retry_counter(failed) {
                warn!(
                    event_name = "usage_terminal_direct_fallback_failed",
                    log_type = "event",
                    usage_event_type = ?event.event_type,
                    request_id = %event.request_id,
                    failed_total = failed,
                    fallback,
                    "usage runtime terminal direct fallback failed"
                );
            }
            false
        }
    }

    pub(super) async fn write_event_direct<T>(&self, data: &T, event: &UsageEvent) -> bool
    where
        T: UsageRuntimeAccess,
    {
        match build_upsert_usage_record_from_event(event) {
            Ok(record) => match catch_usage_writer_panic(
                "direct usage upsert",
                data.upsert_usage_record(record),
            )
            .await
            {
                Ok(Some(stored)) => {
                    if let Err(err) = settle_usage_after_upsert(data, &stored, event).await {
                        warn!(
                            event_name = "usage_terminal_settlement_failed",
                            log_type = "event",
                            request_id = %event.request_id,
                            error = %err,
                            "usage runtime failed to settle terminal usage directly"
                        );
                        return false;
                    }
                    true
                }
                Ok(None) => true,
                Err(err) => {
                    warn!(
                        event_name = "usage_event_upsert_failed",
                        log_type = "event",
                        usage_event_type = ?event.event_type,
                        request_id = %event.request_id,
                        error = %err,
                        "usage runtime failed to upsert usage event directly"
                    );
                    false
                }
            },
            Err(err) => {
                warn!(
                    event_name = "usage_event_upsert_build_failed",
                    log_type = "event",
                    usage_event_type = ?event.event_type,
                    request_id = %event.request_id,
                    error = %err,
                    "usage runtime failed to build usage event upsert"
                );
                false
            }
        }
    }
}
