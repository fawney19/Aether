//! Usage runtime configuration, shared contracts, construction and shutdown.

mod capture;
mod coalescer;
mod delay;
mod first_byte;
mod metrics;
mod ordered;
mod pending;
mod persistence;
mod recording;
mod retry;
mod submission;
mod supervisor;
mod terminal_limits;
mod terminal_seed;
mod terminal_worker;

#[cfg(test)]
mod tests;

#[cfg(test)]
use capture::prepare_event_capture_memory;

use crate::shutdown::UsageShutdownState;
use crate::{UsageEvent, UsageRecordWriter, UsageRuntimeConfig, UsageSettlementWriter};
use aether_data_contracts::DataLayerError;
use aether_runtime_state::RuntimeQueueStore;
use async_trait::async_trait;
use capture::UsageBodyCapturePolicyCacheEntry;
use coalescer::{run_lifecycle_coalescer_compactor, LifecycleEventCoalescer};
use delay::{LifecycleDelayDispatcher, LifecycleEnqueueState};
use first_byte::FirstBytePersistenceDispatcher;
use futures_util::FutureExt;
use ordered::OrderedLifecycleDispatcher;
use pending::PendingPersistenceDispatcher;
use retry::UsageEnqueueRetryDispatcher;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use submission::LifecycleSubmissionDispatcher;
use supervisor::UsageWorkerSupervisorState;
use terminal_limits::{
    terminal_direct_fallback_limit, terminal_submission_limit, TerminalDirectFallbackState,
    TerminalSubmissionState, TERMINAL_DIRECT_FALLBACK_DEFAULT_MAX_IN_FLIGHT,
};
use terminal_worker::TerminalExecutionDispatcher;

#[async_trait]
pub trait UsageBillingEventEnricher: Send + Sync {
    async fn enrich_usage_event(&self, event: &mut UsageEvent) -> Result<(), DataLayerError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UsageRequestRecordLevel {
    #[default]
    Basic,
    Full,
}

pub const DEFAULT_USAGE_REQUEST_BODY_CAPTURE_LIMIT_BYTES: usize = usize::MAX;
pub const DEFAULT_USAGE_RESPONSE_BODY_CAPTURE_LIMIT_BYTES: usize = usize::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageBodyCapturePolicy {
    pub record_level: UsageRequestRecordLevel,
    pub compact_base64_images: bool,
    pub max_body_bytes: Option<usize>,
}

impl Default for UsageBodyCapturePolicy {
    fn default() -> Self {
        Self {
            record_level: UsageRequestRecordLevel::Basic,
            compact_base64_images: false,
            max_body_bytes: None,
        }
    }
}

#[async_trait]
pub trait UsageRuntimeAccess:
    UsageRecordWriter + UsageSettlementWriter + UsageBillingEventEnricher + Send + Sync
{
    fn has_usage_writer(&self) -> bool;
    fn has_usage_worker_queue(&self) -> bool;
    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>>;
    fn supports_first_byte_usage_fast_path(&self) -> bool {
        false
    }
    fn usage_worker_should_defer_for_database_pressure(&self) -> bool {
        false
    }

    async fn body_capture_policy(&self) -> Result<UsageBodyCapturePolicy, DataLayerError> {
        Ok(UsageBodyCapturePolicy::default())
    }

    async fn request_record_level(&self) -> Result<UsageRequestRecordLevel, DataLayerError> {
        Ok(self.body_capture_policy().await?.record_level)
    }
}

#[derive(Debug, Clone)]
pub struct UsageRuntime {
    config: UsageRuntimeConfig,
    shutdown: Arc<UsageShutdownState>,
    body_policy_cache: Arc<tokio::sync::Mutex<Option<UsageBodyCapturePolicyCacheEntry>>>,
    enqueue_retry: Arc<UsageEnqueueRetryDispatcher>,
    worker_supervisor_state: Arc<UsageWorkerSupervisorState>,
    worker_record_gate: Option<Arc<UsageWorkerRecordConcurrencyGate>>,
    terminal_submission_state: Arc<TerminalSubmissionState>,
    terminal_execution: Arc<TerminalExecutionDispatcher>,
    terminal_enqueue_state: Arc<LifecycleEnqueueState>,
    terminal_direct_fallback_state: Arc<TerminalDirectFallbackState>,
    lifecycle_enqueue_state: Arc<LifecycleEnqueueState>,
    lifecycle_coalescer: Arc<LifecycleEventCoalescer>,
    lifecycle_delay: Arc<LifecycleDelayDispatcher>,
    lifecycle_submission: Arc<LifecycleSubmissionDispatcher>,
    ordered_lifecycle: Arc<OrderedLifecycleDispatcher>,
    pending_persistence: Arc<PendingPersistenceDispatcher>,
    first_byte_persistence: Arc<FirstBytePersistenceDispatcher>,
}

#[derive(Debug)]
pub(crate) struct UsageWorkerRecordConcurrencyGate {
    semaphore: tokio::sync::Semaphore,
    limit: usize,
    in_flight: AtomicUsize,
    max_in_flight: AtomicUsize,
    wait_total: AtomicU64,
    deferred_total: AtomicU64,
}

impl UsageWorkerRecordConcurrencyGate {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            semaphore: tokio::sync::Semaphore::new(limit.max(1)),
            limit: limit.max(1),
            in_flight: AtomicUsize::new(0),
            max_in_flight: AtomicUsize::new(0),
            wait_total: AtomicU64::new(0),
            deferred_total: AtomicU64::new(0),
        }
    }

    pub(crate) fn limit(&self) -> usize {
        self.limit
    }

    pub(crate) fn in_flight(&self) -> usize {
        self.in_flight.load(Ordering::Acquire)
    }

    pub(crate) fn max_in_flight(&self) -> usize {
        self.max_in_flight.load(Ordering::Acquire)
    }

    pub(crate) fn wait_total(&self) -> u64 {
        self.wait_total.load(Ordering::Acquire)
    }

    pub(crate) fn deferred_total(&self) -> u64 {
        self.deferred_total.load(Ordering::Acquire)
    }

    pub(crate) fn record_deferred(&self) {
        self.deferred_total.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) async fn acquire(&self) -> UsageWorkerRecordConcurrencyPermit<'_> {
        if self.semaphore.available_permits() == 0 {
            self.wait_total.fetch_add(1, Ordering::AcqRel);
        }
        let permit = self
            .semaphore
            .acquire()
            .await
            .expect("usage worker record gate semaphore should not be closed");
        let active = self.in_flight.fetch_add(1, Ordering::AcqRel) + 1;
        self.max_in_flight.fetch_max(active, Ordering::AcqRel);
        UsageWorkerRecordConcurrencyPermit {
            gate: self,
            _permit: permit,
        }
    }

    fn try_acquire(&self) -> Option<UsageWorkerRecordConcurrencyPermit<'_>> {
        let permit = self.semaphore.try_acquire().ok()?;
        let active = self.in_flight.fetch_add(1, Ordering::AcqRel) + 1;
        self.max_in_flight.fetch_max(active, Ordering::AcqRel);
        Some(UsageWorkerRecordConcurrencyPermit {
            gate: self,
            _permit: permit,
        })
    }
}

pub(crate) struct UsageWorkerRecordConcurrencyPermit<'a> {
    gate: &'a UsageWorkerRecordConcurrencyGate,
    _permit: tokio::sync::SemaphorePermit<'a>,
}

impl Drop for UsageWorkerRecordConcurrencyPermit<'_> {
    fn drop(&mut self) {
        self.gate.in_flight.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UsageRuntimeMetricsSnapshot {
    pub enabled: bool,
    pub shutdown_started: bool,
    pub producers_in_flight: usize,
    pub delayed_lifecycle_pending: usize,
    pub queue_payload_max_bytes: usize,
    pub queue_payload_downgraded_total: u64,
    pub queue_payload_rejected_total: u64,
    pub queue_read_payload_budget_bytes: usize,
    pub queue_read_batch_payload_bytes: usize,
    pub queue_read_payload_reserved_bytes: usize,
    pub queue_read_payload_waiters: usize,
    pub queue_read_payload_wait_total: u64,
    pub queue_read_actual_field_bytes_total: u64,
    pub queue_read_oversized_entries_total: u64,
    pub queue_read_oversized_batches_total: u64,
    pub dlq_encoding_budget_bytes: usize,
    pub dlq_encoding_max_jobs: usize,
    pub dlq_encoding_reserved_bytes: usize,
    pub dlq_encoding_active_jobs: usize,
    pub dlq_encoding_capacity_rejected_total: u64,
    pub dlq_encoding_oversized_rejected_total: u64,
    pub dlq_encoding_encoded_total: u64,
    pub enqueue_retry_permanent_failure_total: u64,
    pub queue_terminal_events: bool,
    pub queue_lifecycle_events: bool,
    pub worker_count: usize,
    pub worker_autoscale_enabled: bool,
    pub worker_max_count: usize,
    pub worker_record_concurrency_limit: Option<usize>,
    pub worker_record_concurrency_in_flight: usize,
    pub worker_record_concurrency_max_in_flight: usize,
    pub worker_record_concurrency_wait_total: u64,
    pub worker_record_deferred_total: u64,
    pub worker_active_count: usize,
    pub worker_desired_count: usize,
    pub worker_read_batches_total: u64,
    pub worker_read_entries_total: u64,
    pub worker_reclaimed_entries_total: u64,
    pub worker_acked_entries_total: u64,
    pub worker_dead_lettered_entries_total: u64,
    pub worker_process_failures_total: u64,
    pub worker_read_failures_total: u64,
    pub worker_reclaim_failures_total: u64,
    pub retry_deferred_lifecycle_events: bool,
    pub terminal_submission_limit: usize,
    pub terminal_submission_pending: usize,
    pub terminal_submission_max_pending: usize,
    pub terminal_submission_in_flight: usize,
    pub terminal_submission_max_in_flight: usize,
    pub terminal_submission_rejected_total: u64,
    pub terminal_enqueue_in_flight: u64,
    pub terminal_enqueue_deferred_total: u64,
    pub terminal_enqueue_deferred_direct_write_total: u64,
    pub terminal_enqueue_deferred_dropped_total: u64,
    pub terminal_enqueue_deferred_retry_total: u64,
    pub terminal_enqueue_failed_total: u64,
    pub terminal_direct_fallback_limit: usize,
    pub terminal_direct_fallback_in_flight: usize,
    pub terminal_direct_fallback_max_in_flight: usize,
    pub terminal_direct_fallback_succeeded_total: u64,
    pub terminal_direct_fallback_failed_total: u64,
    pub terminal_direct_fallback_rejected_total: u64,
    pub lifecycle_enqueue_in_flight: u64,
    pub lifecycle_enqueue_deferred_total: u64,
    pub lifecycle_enqueue_deferred_dropped_total: u64,
    pub lifecycle_enqueue_deferred_retry_total: u64,
    pub lifecycle_enqueue_failed_total: u64,
    pub lifecycle_submission_capacity: usize,
    pub lifecycle_submission_workers: usize,
    pub lifecycle_submission_pending: usize,
    pub lifecycle_submission_max_pending: usize,
    pub lifecycle_submission_enqueued_total: u64,
    pub lifecycle_submission_coalesced_total: u64,
    pub lifecycle_submission_overflow_total: u64,
    pub lifecycle_submission_processed_total: u64,
    pub ordered_lifecycle_pending: usize,
    pub ordered_lifecycle_max_pending: usize,
    pub pending_persistence_capacity: usize,
    pub pending_persistence_pending: usize,
    pub pending_persistence_max_pending: usize,
    pub pending_persistence_batch_flush_total: u64,
    pub pending_persistence_batch_records_total: u64,
    pub pending_persistence_max_batch_size: usize,
    pub pending_persistence_batch_failed_total: u64,
    pub pending_persistence_retried_total: u64,
    pub pending_persistence_overflow_total: u64,
    pub lifecycle_coalescer_entries: usize,
    pub lifecycle_coalescer_compact_total: u64,
    pub lifecycle_coalescer_compact_entries_scanned_total: u64,
    pub first_byte_persistence_capacity: usize,
    pub first_byte_persistence_pending: usize,
    pub first_byte_persistence_max_pending: usize,
    pub first_byte_persistence_dispatched_total: u64,
    pub first_byte_persistence_overflow_total: u64,
    pub first_byte_persistence_cancelled_total: u64,
    pub first_byte_persistence_direct_succeeded_total: u64,
    pub first_byte_persistence_direct_failed_total: u64,
    pub first_byte_persistence_batch_flush_total: u64,
    pub first_byte_persistence_batch_records_total: u64,
    pub first_byte_persistence_max_batch_size: usize,
    pub first_byte_persistence_batch_failed_total: u64,
    pub first_byte_persistence_fallback_accepted_total: u64,
    pub first_byte_persistence_fallback_failed_total: u64,
    pub enqueue_retry_scheduled_total: u64,
    pub enqueue_retry_recovered_total: u64,
    pub enqueue_retry_pending: u64,
    pub enqueue_retry_failed_total: u64,
    pub enqueue_retry_closed_or_unavailable_total: u64,
    pub event_capture_memory_budget_bytes: usize,
    pub event_capture_memory_retained_bytes: usize,
    pub event_capture_memory_downgraded_total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageQueueHealthSnapshot {
    pub enabled: bool,
    pub configured: bool,
    pub stream_key: String,
    pub consumer_group: String,
    pub dlq_stream_key: String,
    pub stream_length: u64,
    pub group_pending: u64,
    pub group_lag: Option<u64>,
    pub oldest_pending_idle_ms: Option<u64>,
    pub dlq_length: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TerminalPersistenceOutcome {
    Queued,
    PersistedDirectly,
    BufferedForRetry,
    Failed,
}

impl Default for UsageRuntime {
    fn default() -> Self {
        Self::disabled()
    }
}

impl UsageRuntime {
    pub fn disabled() -> Self {
        let terminal_execution = TerminalExecutionDispatcher::disabled();
        Self {
            config: UsageRuntimeConfig::disabled(),
            shutdown: Arc::new(UsageShutdownState::default()),
            body_policy_cache: Arc::new(tokio::sync::Mutex::new(None)),
            enqueue_retry: UsageEnqueueRetryDispatcher::disabled(),
            worker_supervisor_state: Arc::new(UsageWorkerSupervisorState::default()),
            worker_record_gate: None,
            terminal_submission_state: Arc::new(TerminalSubmissionState::new(1)),
            terminal_execution: Arc::clone(&terminal_execution),
            terminal_enqueue_state: Arc::new(LifecycleEnqueueState::default()),
            terminal_direct_fallback_state: Arc::new(TerminalDirectFallbackState::new(
                TERMINAL_DIRECT_FALLBACK_DEFAULT_MAX_IN_FLIGHT,
            )),
            lifecycle_enqueue_state: Arc::new(LifecycleEnqueueState::default()),
            lifecycle_coalescer: Arc::new(LifecycleEventCoalescer::default()),
            lifecycle_delay: LifecycleDelayDispatcher::disabled(),
            lifecycle_submission: LifecycleSubmissionDispatcher::disabled(),
            ordered_lifecycle: OrderedLifecycleDispatcher::disabled(terminal_execution),
            pending_persistence: PendingPersistenceDispatcher::disabled(),
            first_byte_persistence: FirstBytePersistenceDispatcher::disabled(),
        }
    }

    pub fn new(config: UsageRuntimeConfig) -> Result<Self, DataLayerError> {
        config.validate()?;
        let shutdown = Arc::new(UsageShutdownState::default());
        let enqueue_retry = UsageEnqueueRetryDispatcher::spawn(config.clone(), &shutdown);
        let worker_record_gate = config
            .worker_record_concurrency_limit
            .map(UsageWorkerRecordConcurrencyGate::new)
            .map(Arc::new);
        let lifecycle_enqueue_state = Arc::new(LifecycleEnqueueState::default());
        let lifecycle_coalescer = Arc::new(LifecycleEventCoalescer::new(
            config.enqueue_retry_buffer_capacity,
        ));
        if config.enabled {
            shutdown
                .tasks
                .spawn(run_lifecycle_coalescer_compactor(Arc::downgrade(
                    &lifecycle_coalescer,
                )));
        }
        let terminal_submission_state = Arc::new(TerminalSubmissionState::new(
            terminal_submission_limit(&config),
        ));
        let terminal_execution = TerminalExecutionDispatcher::spawn(&config);
        let ordered_lifecycle = OrderedLifecycleDispatcher::spawn(
            &config,
            Arc::clone(&terminal_execution),
            &shutdown.tasks,
        );
        let pending_persistence = PendingPersistenceDispatcher::spawn(&config, &shutdown.tasks);
        let terminal_direct_fallback_state = Arc::new(TerminalDirectFallbackState::new(
            terminal_direct_fallback_limit(&config),
        ));
        let lifecycle_delay = LifecycleDelayDispatcher::spawn(
            config.clone(),
            Arc::clone(&lifecycle_coalescer),
            Arc::clone(&lifecycle_enqueue_state),
            Arc::clone(&enqueue_retry),
            &shutdown,
        );
        let lifecycle_submission = LifecycleSubmissionDispatcher::spawn(&config, &shutdown.tasks);
        let first_byte_persistence =
            FirstBytePersistenceDispatcher::spawn(&config, &shutdown.tasks);
        Ok(Self {
            config,
            shutdown,
            body_policy_cache: Arc::new(tokio::sync::Mutex::new(None)),
            enqueue_retry,
            worker_supervisor_state: Arc::new(UsageWorkerSupervisorState::default()),
            worker_record_gate,
            terminal_submission_state,
            terminal_execution,
            terminal_enqueue_state: Arc::new(LifecycleEnqueueState::default()),
            terminal_direct_fallback_state,
            lifecycle_enqueue_state,
            lifecycle_coalescer,
            lifecycle_delay,
            lifecycle_submission,
            ordered_lifecycle,
            pending_persistence,
            first_byte_persistence,
        })
    }

    pub fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    /// Call before spawning a request finalizer that can outlive its HTTP body.
    pub fn track_producer(&self) -> crate::UsageProducerGuard {
        self.shutdown.producers.fetch_add(1, Ordering::AcqRel);
        crate::UsageProducerGuard(Arc::clone(&self.shutdown.producers))
    }

    /// Stop request producers before calling. Queued Redis records remain durable
    /// for the next consumer; local retry buffers must reach Redis or the database.
    /// A timeout leaves the remaining work running so shutdown can be retried.
    pub async fn shutdown(&self, timeout: Duration) -> Result<(), DataLayerError> {
        self.shutdown_with_local_queue(timeout, None).await
    }

    /// A process-local queue must also be consumed before stopping its workers.
    pub async fn shutdown_with_local_queue(
        &self,
        timeout: Duration,
        local_queue: Option<Arc<dyn RuntimeQueueStore>>,
    ) -> Result<(), DataLayerError> {
        let drain = async {
            let _lock = self.shutdown.lock.lock().await;
            while self.shutdown.producers.load(Ordering::Acquire) != 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            self.lifecycle_submission.state.admission.close();
            self.shutdown.drain.send_replace(true);
            while self.local_work_pending() != 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            if self.config.enabled {
                if let Some(queue) = &local_queue {
                    loop {
                        let stats = queue
                            .stats(&self.config.stream_key, Some(&self.config.consumer_group))
                            .await?;
                        if stats.stream_length == 0
                            || (stats.group_pending == 0 && stats.group_lag == Some(0))
                        {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    if queue
                        .stats(&self.config.dlq_stream_key, None)
                        .await?
                        .stream_length
                        != 0
                    {
                        return Err(DataLayerError::InvalidInput(
                            "local usage dead-letter queue must be recovered before shutdown"
                                .into(),
                        ));
                    }
                }
            }
            self.terminal_submission_state.semaphore.close();
            self.shutdown.worker_control.request_shutdown();
            while self.shutdown.supervisors.load(Ordering::Acquire) != 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            self.shutdown.tasks.stop_idle().await;
            Ok(())
        };
        tokio::time::timeout(timeout, drain).await.map_err(|_| {
            DataLayerError::TimedOut(format!(
                "usage shutdown incomplete: producers={}, local_work={}, retry_pending={}, workers={}",
                self.shutdown.producers.load(Ordering::Acquire),
                self.local_work_pending(),
                self.enqueue_retry.pending(),
                self.shutdown.supervisors.load(Ordering::Acquire),
            ))
        })?
    }

    fn local_work_pending(&self) -> u64 {
        let snapshot = self.metrics_snapshot();
        // Admission lives through every ordered handoff, including gaps between
        // per-stage gauges. Delayed events and retry buffers retain separate permits.
        let admitted = self.lifecycle_submission.state.capacity.saturating_sub(
            self.lifecycle_submission
                .state
                .admission
                .available_permits(),
        );
        [
            admitted as u64,
            snapshot.delayed_lifecycle_pending as u64,
            snapshot.lifecycle_submission_pending as u64,
            snapshot.ordered_lifecycle_pending as u64,
            snapshot.pending_persistence_pending as u64,
            snapshot.first_byte_persistence_pending as u64,
            snapshot.terminal_submission_pending as u64,
            snapshot.terminal_submission_in_flight as u64,
            snapshot.terminal_enqueue_in_flight,
            snapshot.terminal_direct_fallback_in_flight as u64,
            snapshot.lifecycle_enqueue_in_flight,
            snapshot.enqueue_retry_pending,
        ]
        .into_iter()
        .fold(0_u64, u64::saturating_add)
    }

    fn track_worker(&self) -> crate::UsageProducerGuard {
        self.shutdown.supervisors.fetch_add(1, Ordering::AcqRel);
        crate::UsageProducerGuard(Arc::clone(&self.shutdown.supervisors))
    }
}

async fn catch_usage_writer_panic<T, F>(
    operation: &'static str,
    future: F,
) -> Result<T, DataLayerError>
where
    F: Future<Output = Result<T, DataLayerError>>,
{
    match AssertUnwindSafe(future).catch_unwind().await {
        Ok(result) => result,
        Err(_) => Err(DataLayerError::UnexpectedValue(format!(
            "{operation} panicked"
        ))),
    }
}

fn fnv_hash(bytes: &[u8]) -> u64 {
    const FNV_OFFSET: u64 = 14_695_981_039_346_656_037;
    const FNV_PRIME: u64 = 1_099_511_628_211;

    let mut hash = FNV_OFFSET;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

fn should_log_usage_retry_counter(value: u64) -> bool {
    value <= 8 || value.is_power_of_two() || value.is_multiple_of(1_000)
}

fn join_error_to_data_layer(err: tokio::task::JoinError) -> DataLayerError {
    DataLayerError::UnexpectedValue(format!("usage builder task join failed: {err}"))
}

fn now_unix_secs() -> u64 {
    now_unix_ms() / 1_000
}

fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
