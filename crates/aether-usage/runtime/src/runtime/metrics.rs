//! Snapshot worker, queue and persistence counters without starting new work.

use super::{
    UsageQueueHealthSnapshot, UsageRuntime, UsageRuntimeAccess, UsageRuntimeMetricsSnapshot,
};
use aether_data_contracts::DataLayerError;
use aether_runtime_state::RuntimeQueueStats;
use std::sync::atomic::Ordering;

impl UsageRuntime {
    pub fn metrics_snapshot(&self) -> UsageRuntimeMetricsSnapshot {
        let (
            event_capture_memory_budget_bytes,
            event_capture_memory_retained_bytes,
            event_capture_memory_downgraded_total,
        ) = crate::event_capture_budget::capture_memory_metrics();
        let (queue_payload_downgraded_total, queue_payload_rejected_total) =
            crate::queue::payload_encoding_totals();
        let queue_read = crate::queue_read_budget::queue_read_budget_metrics();
        let dlq_encoding = crate::dead_letter_encoding::dead_letter_encoding_metrics();
        UsageRuntimeMetricsSnapshot {
            queue_payload_max_bytes: self.config.queue_payload_max_bytes,
            queue_payload_downgraded_total,
            queue_payload_rejected_total,
            queue_read_payload_budget_bytes: queue_read.limit_bytes,
            queue_read_batch_payload_bytes: queue_read.batch_limit_bytes,
            queue_read_payload_reserved_bytes: queue_read.reserved_bytes,
            queue_read_payload_waiters: queue_read.waiters,
            queue_read_payload_wait_total: queue_read.wait_total,
            queue_read_actual_field_bytes_total: queue_read.actual_field_bytes_total,
            queue_read_oversized_entries_total: queue_read.oversized_entries_total,
            queue_read_oversized_batches_total: queue_read.oversized_batches_total,
            dlq_encoding_budget_bytes: dlq_encoding.limit_bytes,
            dlq_encoding_max_jobs: dlq_encoding.job_limit,
            dlq_encoding_reserved_bytes: dlq_encoding.reserved_bytes,
            dlq_encoding_active_jobs: dlq_encoding.active_jobs,
            dlq_encoding_capacity_rejected_total: dlq_encoding.capacity_rejected_total,
            dlq_encoding_oversized_rejected_total: dlq_encoding.oversized_rejected_total,
            dlq_encoding_encoded_total: dlq_encoding.encoded_total,
            enqueue_retry_permanent_failure_total: self.enqueue_retry.permanent_failure_total(),
            event_capture_memory_budget_bytes,
            event_capture_memory_retained_bytes,
            event_capture_memory_downgraded_total,
            enabled: self.config.enabled,
            queue_terminal_events: self.config.queue_terminal_events,
            shutdown_started: *self.shutdown.drain.borrow(),
            producers_in_flight: self.shutdown.producers.load(Ordering::Acquire),
            delayed_lifecycle_pending: self.lifecycle_delay.sender.as_ref().map_or(0, |sender| {
                sender
                    .max_capacity()
                    .saturating_sub(self.lifecycle_delay.admission.available_permits())
            }),
            queue_lifecycle_events: self.config.queue_lifecycle_events,
            worker_count: self.config.worker_count,
            worker_autoscale_enabled: self.config.worker_autoscale_enabled,
            worker_max_count: self.config.worker_max_count,
            worker_record_concurrency_limit: self
                .worker_record_gate
                .as_ref()
                .map(|gate| gate.limit()),
            worker_record_concurrency_in_flight: self
                .worker_record_gate
                .as_ref()
                .map(|gate| gate.in_flight())
                .unwrap_or_default(),
            worker_record_concurrency_max_in_flight: self
                .worker_record_gate
                .as_ref()
                .map(|gate| gate.max_in_flight())
                .unwrap_or_default(),
            worker_record_concurrency_wait_total: self
                .worker_record_gate
                .as_ref()
                .map(|gate| gate.wait_total())
                .unwrap_or_default(),
            worker_record_deferred_total: self
                .worker_record_gate
                .as_ref()
                .map(|gate| gate.deferred_total())
                .unwrap_or_default(),
            worker_active_count: self
                .worker_supervisor_state
                .active_count
                .load(Ordering::Acquire),
            worker_desired_count: self
                .worker_supervisor_state
                .desired_count
                .load(Ordering::Acquire),
            worker_read_batches_total: self
                .worker_supervisor_state
                .read_batches_total
                .load(Ordering::Acquire),
            worker_read_entries_total: self
                .worker_supervisor_state
                .read_entries_total
                .load(Ordering::Acquire),
            worker_reclaimed_entries_total: self
                .worker_supervisor_state
                .reclaimed_entries_total
                .load(Ordering::Acquire),
            worker_acked_entries_total: self
                .worker_supervisor_state
                .acked_entries_total
                .load(Ordering::Acquire),
            worker_dead_lettered_entries_total: self
                .worker_supervisor_state
                .dead_lettered_entries_total
                .load(Ordering::Acquire),
            worker_process_failures_total: self
                .worker_supervisor_state
                .process_failures_total
                .load(Ordering::Acquire),
            worker_read_failures_total: self
                .worker_supervisor_state
                .read_failures_total
                .load(Ordering::Acquire),
            worker_reclaim_failures_total: self
                .worker_supervisor_state
                .reclaim_failures_total
                .load(Ordering::Acquire),
            retry_deferred_lifecycle_events: self.config.retry_deferred_lifecycle_events,
            terminal_submission_limit: self.terminal_submission_state.limit(),
            terminal_submission_pending: self.terminal_submission_state.pending(),
            terminal_submission_max_pending: self.terminal_submission_state.max_pending(),
            terminal_submission_in_flight: self.terminal_submission_state.in_flight(),
            terminal_submission_max_in_flight: self.terminal_submission_state.max_in_flight(),
            terminal_submission_rejected_total: self.terminal_submission_state.rejected_total(),
            terminal_enqueue_in_flight: self.terminal_enqueue_state.in_flight(),
            terminal_enqueue_deferred_total: self.terminal_enqueue_state.deferred_total(),
            terminal_enqueue_deferred_direct_write_total: self
                .terminal_enqueue_state
                .deferred_direct_write_total(),
            terminal_enqueue_deferred_dropped_total: self
                .terminal_enqueue_state
                .deferred_dropped_total(),
            terminal_enqueue_deferred_retry_total: self
                .terminal_enqueue_state
                .deferred_retry_total(),
            terminal_enqueue_failed_total: self.terminal_enqueue_state.failed_total(),
            terminal_direct_fallback_limit: self.terminal_direct_fallback_state.limit(),
            terminal_direct_fallback_in_flight: self.terminal_direct_fallback_state.in_flight(),
            terminal_direct_fallback_max_in_flight: self
                .terminal_direct_fallback_state
                .max_in_flight(),
            terminal_direct_fallback_succeeded_total: self
                .terminal_direct_fallback_state
                .succeeded_total(),
            terminal_direct_fallback_failed_total: self
                .terminal_direct_fallback_state
                .failed_total(),
            terminal_direct_fallback_rejected_total: self
                .terminal_direct_fallback_state
                .rejected_total(),
            lifecycle_enqueue_in_flight: self.lifecycle_enqueue_state.in_flight(),
            lifecycle_enqueue_deferred_total: self.lifecycle_enqueue_state.deferred_total(),
            lifecycle_enqueue_deferred_dropped_total: self
                .lifecycle_enqueue_state
                .deferred_dropped_total(),
            lifecycle_enqueue_deferred_retry_total: self
                .lifecycle_enqueue_state
                .deferred_retry_total(),
            lifecycle_enqueue_failed_total: self.lifecycle_enqueue_state.failed_total(),
            lifecycle_submission_capacity: self.lifecycle_submission.state.capacity,
            lifecycle_submission_workers: self.lifecycle_submission.state.workers,
            lifecycle_submission_pending: self
                .lifecycle_submission
                .state
                .pending
                .load(Ordering::Acquire),
            lifecycle_submission_max_pending: self
                .lifecycle_submission
                .state
                .max_pending
                .load(Ordering::Acquire),
            lifecycle_submission_enqueued_total: self
                .lifecycle_submission
                .state
                .enqueued_total
                .load(Ordering::Acquire),
            lifecycle_submission_coalesced_total: self
                .lifecycle_submission
                .state
                .coalesced_total
                .load(Ordering::Acquire),
            lifecycle_submission_overflow_total: self
                .lifecycle_submission
                .state
                .overflow_total
                .load(Ordering::Acquire),
            lifecycle_submission_processed_total: self
                .lifecycle_submission
                .state
                .processed_total
                .load(Ordering::Acquire),
            ordered_lifecycle_pending: self
                .ordered_lifecycle
                .core
                .state
                .pending
                .load(Ordering::Acquire),
            ordered_lifecycle_max_pending: self
                .ordered_lifecycle
                .core
                .state
                .max_pending
                .load(Ordering::Acquire),
            pending_persistence_capacity: self.pending_persistence.state.capacity,
            pending_persistence_pending: self
                .pending_persistence
                .state
                .pending
                .load(Ordering::Acquire),
            pending_persistence_max_pending: self
                .pending_persistence
                .state
                .max_pending
                .load(Ordering::Acquire),
            pending_persistence_batch_flush_total: self
                .pending_persistence
                .state
                .batch_flush_total
                .load(Ordering::Acquire),
            pending_persistence_batch_records_total: self
                .pending_persistence
                .state
                .batch_records_total
                .load(Ordering::Acquire),
            pending_persistence_max_batch_size: self
                .pending_persistence
                .state
                .max_batch_size
                .load(Ordering::Acquire),
            pending_persistence_batch_failed_total: self
                .pending_persistence
                .state
                .batch_failed_total
                .load(Ordering::Acquire),
            pending_persistence_retried_total: self
                .pending_persistence
                .state
                .retried_total
                .load(Ordering::Acquire),
            pending_persistence_overflow_total: self
                .pending_persistence
                .state
                .overflow_total
                .load(Ordering::Acquire),
            lifecycle_coalescer_entries: self
                .lifecycle_coalescer
                .entry_count
                .load(Ordering::Acquire),
            lifecycle_coalescer_compact_total: self
                .lifecycle_coalescer
                .compact_total
                .load(Ordering::Acquire),
            lifecycle_coalescer_compact_entries_scanned_total: self
                .lifecycle_coalescer
                .compact_entries_scanned_total
                .load(Ordering::Acquire),
            first_byte_persistence_capacity: self.first_byte_persistence.state.capacity,
            first_byte_persistence_pending: self
                .first_byte_persistence
                .state
                .pending
                .load(Ordering::Acquire),
            first_byte_persistence_max_pending: self
                .first_byte_persistence
                .state
                .max_pending
                .load(Ordering::Acquire),
            first_byte_persistence_dispatched_total: self
                .first_byte_persistence
                .state
                .dispatched_total
                .load(Ordering::Acquire),
            first_byte_persistence_overflow_total: self
                .first_byte_persistence
                .state
                .overflow_total
                .load(Ordering::Acquire),
            first_byte_persistence_cancelled_total: self
                .first_byte_persistence
                .state
                .cancelled_total
                .load(Ordering::Acquire),
            first_byte_persistence_direct_succeeded_total: self
                .first_byte_persistence
                .state
                .direct_succeeded_total
                .load(Ordering::Acquire),
            first_byte_persistence_direct_failed_total: self
                .first_byte_persistence
                .state
                .direct_failed_total
                .load(Ordering::Acquire),
            first_byte_persistence_batch_flush_total: self
                .first_byte_persistence
                .state
                .batch_flush_total
                .load(Ordering::Acquire),
            first_byte_persistence_batch_records_total: self
                .first_byte_persistence
                .state
                .batch_records_total
                .load(Ordering::Acquire),
            first_byte_persistence_max_batch_size: self
                .first_byte_persistence
                .state
                .max_batch_size
                .load(Ordering::Acquire),
            first_byte_persistence_batch_failed_total: self
                .first_byte_persistence
                .state
                .batch_failed_total
                .load(Ordering::Acquire),
            first_byte_persistence_fallback_accepted_total: self
                .first_byte_persistence
                .state
                .fallback_accepted_total
                .load(Ordering::Acquire),
            first_byte_persistence_fallback_failed_total: self
                .first_byte_persistence
                .state
                .fallback_failed_total
                .load(Ordering::Acquire),
            enqueue_retry_scheduled_total: self.enqueue_retry.scheduled_total(),
            enqueue_retry_recovered_total: self.enqueue_retry.recovered_total(),
            enqueue_retry_pending: self.enqueue_retry.pending(),
            enqueue_retry_failed_total: self.enqueue_retry.retry_failed_total(),
            enqueue_retry_closed_or_unavailable_total: self
                .enqueue_retry
                .closed_or_unavailable_total(),
        }
    }

    pub async fn queue_health_snapshot<T>(
        &self,
        data: &T,
    ) -> Result<UsageQueueHealthSnapshot, DataLayerError>
    where
        T: UsageRuntimeAccess,
    {
        let mut snapshot = UsageQueueHealthSnapshot {
            enabled: self.config.enabled,
            configured: false,
            stream_key: self.config.stream_key.clone(),
            consumer_group: self.config.consumer_group.clone(),
            dlq_stream_key: self.config.dlq_stream_key.clone(),
            stream_length: 0,
            group_pending: 0,
            group_lag: None,
            oldest_pending_idle_ms: None,
            dlq_length: 0,
        };
        if !self.config.enabled {
            return Ok(snapshot);
        }
        let Some(runner) = data.usage_worker_queue() else {
            return Ok(snapshot);
        };
        snapshot.configured = true;
        let stream_stats = runner
            .stats(&self.config.stream_key, Some(&self.config.consumer_group))
            .await?;
        let dlq_stats = runner.stats(&self.config.dlq_stream_key, None).await?;
        snapshot.apply_stream_stats(stream_stats);
        snapshot.dlq_length = dlq_stats.stream_length;
        Ok(snapshot)
    }
}

impl UsageQueueHealthSnapshot {
    fn apply_stream_stats(&mut self, stats: RuntimeQueueStats) {
        self.stream_length = stats.stream_length;
        self.group_pending = stats.group_pending;
        self.group_lag = stats.group_lag;
        self.oldest_pending_idle_ms = stats.oldest_pending_idle_ms;
    }
}
