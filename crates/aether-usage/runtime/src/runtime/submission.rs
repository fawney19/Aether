//! Admit and dispatch lifecycle records with bounded capacity and per-request ordering.

use super::ordered::{
    OrderedLifecycleBarrierItem, OrderedLifecycleCompletion, OrderedLifecycleDegradedItem,
    OrderedLifecycleDispatcher, OrderedLifecycleJob, OrderedLifecyclePayload,
};
use super::retry::retry_worker_index;
use super::terminal_seed::LifecycleTerminalUsageSeed;
use super::{should_log_usage_retry_counter, UsageRuntime, UsageRuntimeAccess};
use crate::executor::spawn_on_usage_background_runtime;
use crate::shutdown::UsageBackgroundTasks;
use crate::{LifecycleUsageSeed, UsageEvent, UsageRuntimeConfig};
use aether_contracts::ExecutionTelemetry;
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use tokio::sync::mpsc;
use tracing::warn;

pub(super) const LIFECYCLE_SUBMISSION_MAX_BUFFER: usize = 1_048_576;
const LIFECYCLE_SUBMISSION_MAX_WORKERS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum LifecycleSubmissionPriority {
    Pending,
    Streaming,
    FirstByte,
    Terminal,
}

pub(super) type LifecycleAdmissionPermit = Arc<tokio::sync::OwnedSemaphorePermit>;

#[derive(Debug)]
pub(super) struct LifecycleSubmissionState {
    pub(super) capacity: usize,
    pub(super) workers: usize,
    pub(super) admission: Arc<tokio::sync::Semaphore>,
    pub(super) pending: AtomicUsize,
    pub(super) max_pending: AtomicUsize,
    pub(super) enqueued_total: AtomicU64,
    pub(super) coalesced_total: AtomicU64,
    pub(super) overflow_total: AtomicU64,
    pub(super) processed_total: AtomicU64,
}

impl LifecycleSubmissionState {
    pub(super) fn new(capacity: usize, workers: usize) -> Self {
        Self {
            capacity,
            workers,
            admission: Arc::new(tokio::sync::Semaphore::new(capacity)),
            ..Self::default()
        }
    }

    fn try_admit(&self) -> Option<LifecycleAdmissionPermit> {
        Arc::clone(&self.admission)
            .try_acquire_owned()
            .ok()
            .map(Arc::new)
    }

    async fn admit(&self) -> Option<LifecycleAdmissionPermit> {
        Arc::clone(&self.admission)
            .acquire_owned()
            .await
            .ok()
            .map(Arc::new)
    }

    fn record_enqueued(&self) -> usize {
        self.enqueued_total.fetch_add(1, Ordering::AcqRel);
        let pending = self.pending.fetch_add(1, Ordering::AcqRel) + 1;
        self.max_pending.fetch_max(pending, Ordering::AcqRel);
        pending
    }

    fn record_processed(&self) {
        self.pending.fetch_sub(1, Ordering::AcqRel);
        self.processed_total.fetch_add(1, Ordering::AcqRel);
    }

    fn record_coalesced(&self) {
        self.coalesced_total.fetch_add(1, Ordering::AcqRel);
    }
}

impl Default for LifecycleSubmissionState {
    fn default() -> Self {
        Self {
            capacity: 0,
            workers: 0,
            admission: Arc::new(tokio::sync::Semaphore::new(0)),
            pending: AtomicUsize::new(0),
            max_pending: AtomicUsize::new(0),
            enqueued_total: AtomicU64::new(0),
            coalesced_total: AtomicU64::new(0),
            overflow_total: AtomicU64::new(0),
            processed_total: AtomicU64::new(0),
        }
    }
}

struct LifecycleSubmissionEnvelope {
    item: Box<dyn LifecycleSubmissionItem>,
    admission: LifecycleAdmissionPermit,
}

#[async_trait]
pub(super) trait LifecycleSubmissionItem: Send {
    fn request_id(&self) -> &str;
    fn priority(&self) -> LifecycleSubmissionPriority;
    async fn execute(self: Box<Self>, admission: LifecycleAdmissionPermit);
}

pub(super) struct LifecycleSubmissionBarrierItem {
    pub(super) request_id: String,
    pub(super) ordered_lifecycle: Arc<OrderedLifecycleDispatcher>,
    pub(super) completion: tokio::sync::oneshot::Sender<OrderedLifecycleCompletion>,
}

#[async_trait]
impl LifecycleSubmissionItem for LifecycleSubmissionBarrierItem {
    fn request_id(&self) -> &str {
        &self.request_id
    }

    fn priority(&self) -> LifecycleSubmissionPriority {
        LifecycleSubmissionPriority::Terminal
    }

    async fn execute(self: Box<Self>, admission: LifecycleAdmissionPermit) {
        self.ordered_lifecycle.dispatch(
            Box::new(OrderedLifecycleBarrierItem {
                request_id: self.request_id,
                completion: self.completion,
            }),
            admission,
        );
    }
}

pub(super) enum LifecycleSubmissionPayload {
    Pending {
        seed: LifecycleUsageSeed,
        observed_at_unix_secs: u64,
    },
    Streaming {
        seed: LifecycleUsageSeed,
        status_code: u16,
        telemetry: Option<ExecutionTelemetry>,
        observed_at_unix_secs: u64,
    },
    Active {
        seed: LifecycleUsageSeed,
        observed_at_unix_secs: u64,
    },
    TerminalSeed {
        seed: LifecycleTerminalUsageSeed,
        observed_at_unix_ms: u64,
    },
    Terminal {
        event: UsageEvent,
        direct: bool,
        completion: Option<tokio::sync::oneshot::Sender<()>>,
    },
}

pub(super) struct LifecycleSubmissionJob<T> {
    pub(super) runtime: UsageRuntime,
    pub(super) data: T,
    pub(super) request_id: String,
    pub(super) payload: LifecycleSubmissionPayload,
}

#[async_trait]
impl<T> LifecycleSubmissionItem for LifecycleSubmissionJob<T>
where
    T: UsageRuntimeAccess + Clone + 'static,
{
    fn request_id(&self) -> &str {
        &self.request_id
    }

    fn priority(&self) -> LifecycleSubmissionPriority {
        match &self.payload {
            LifecycleSubmissionPayload::Pending { .. } => LifecycleSubmissionPriority::Pending,
            LifecycleSubmissionPayload::Streaming { telemetry, .. }
                if telemetry.as_ref().and_then(|value| value.ttfb_ms).is_some() =>
            {
                LifecycleSubmissionPriority::FirstByte
            }
            LifecycleSubmissionPayload::Streaming { .. } => LifecycleSubmissionPriority::Streaming,
            LifecycleSubmissionPayload::Active { .. } => LifecycleSubmissionPriority::Streaming,
            LifecycleSubmissionPayload::TerminalSeed { .. } => {
                LifecycleSubmissionPriority::Terminal
            }
            LifecycleSubmissionPayload::Terminal { .. } => LifecycleSubmissionPriority::Terminal,
        }
    }

    async fn execute(self: Box<Self>, admission: LifecycleAdmissionPermit) {
        let Self {
            runtime,
            data,
            request_id,
            payload,
        } = *self;
        let (phase, result) = match payload {
            LifecycleSubmissionPayload::Pending {
                seed,
                observed_at_unix_secs,
            } => (
                "pending",
                crate::write::build_pending_usage_event_from_owned_seed(
                    seed,
                    observed_at_unix_secs,
                ),
            ),
            LifecycleSubmissionPayload::Streaming {
                seed,
                status_code,
                telemetry,
                observed_at_unix_secs,
            } => (
                "streaming",
                crate::write::build_streaming_usage_event_from_owned_seed(
                    seed,
                    status_code,
                    telemetry,
                    observed_at_unix_secs,
                ),
            ),
            LifecycleSubmissionPayload::Active {
                seed,
                observed_at_unix_secs,
            } => (
                "streaming",
                crate::write::build_active_usage_event_from_owned_seed(seed, observed_at_unix_secs),
            ),
            LifecycleSubmissionPayload::TerminalSeed {
                seed,
                observed_at_unix_ms,
            } => {
                let ordered_lifecycle = Arc::clone(&runtime.ordered_lifecycle);
                ordered_lifecycle.dispatch(
                    Box::new(OrderedLifecycleJob {
                        runtime,
                        data,
                        request_id,
                        payload: OrderedLifecyclePayload::TerminalSeed {
                            seed,
                            observed_at_unix_ms,
                        },
                    }),
                    admission,
                );
                return;
            }
            LifecycleSubmissionPayload::Terminal {
                event,
                direct,
                completion,
            } => {
                let ordered_lifecycle = Arc::clone(&runtime.ordered_lifecycle);
                ordered_lifecycle.dispatch(
                    Box::new(OrderedLifecycleJob {
                        runtime,
                        data,
                        request_id,
                        payload: OrderedLifecyclePayload::Terminal {
                            event,
                            direct,
                            completion,
                        },
                    }),
                    admission,
                );
                return;
            }
        };
        match result {
            Ok(mut event) => {
                runtime
                    .apply_body_capture_policy_from_data(&data, &mut event)
                    .await;
                let payload = if event.event_type == crate::UsageEventType::Pending {
                    OrderedLifecyclePayload::Pending { event }
                } else {
                    OrderedLifecyclePayload::Streaming { event }
                };
                let ordered_lifecycle = Arc::clone(&runtime.ordered_lifecycle);
                ordered_lifecycle.dispatch(
                    Box::new(OrderedLifecycleJob {
                        runtime,
                        data,
                        request_id,
                        payload,
                    }),
                    admission,
                );
            }
            Err(err) => {
                warn!(
                    event_name = "usage_lifecycle_submission_build_failed",
                    log_type = "event",
                    request_id = %request_id,
                    lifecycle_phase = phase,
                    error = %err,
                    "usage runtime failed to build a lifecycle event"
                );
                // Preserve ordering through the dispatcher, then degrade this malformed phase so
                // it cannot retain admission or poison the request permanently.
                runtime.ordered_lifecycle.dispatch(
                    Box::new(OrderedLifecycleDegradedItem { request_id }),
                    admission,
                );
            }
        }
    }
}

struct LifecycleSubmissionShard {
    sender: mpsc::UnboundedSender<String>,
    slots: Arc<StdMutex<HashMap<String, LifecycleSubmissionSlot>>>,
    fallback_running: Arc<AtomicBool>,
}

#[derive(Default)]
struct LifecycleSubmissionSlot {
    pending: Option<LifecycleSubmissionEnvelope>,
    streaming: Option<(LifecycleSubmissionPriority, LifecycleSubmissionEnvelope)>,
    terminal: Vec<LifecycleSubmissionEnvelope>,
}

impl LifecycleSubmissionSlot {
    pub(super) fn insert(&mut self, envelope: LifecycleSubmissionEnvelope) -> bool {
        let priority = envelope.item.priority();
        match priority {
            LifecycleSubmissionPriority::Pending => self.pending.replace(envelope).is_some(),
            LifecycleSubmissionPriority::Streaming | LifecycleSubmissionPriority::FirstByte => {
                if self
                    .streaming
                    .as_ref()
                    .is_some_and(|(current, _)| *current > priority)
                {
                    return true;
                }
                self.streaming.replace((priority, envelope)).is_some()
            }
            LifecycleSubmissionPriority::Terminal => {
                self.terminal.push(envelope);
                false
            }
        }
    }

    pub(super) async fn execute(self) {
        if let Some(envelope) = self.pending {
            envelope.item.execute(envelope.admission).await;
        }
        if let Some((_, envelope)) = self.streaming {
            envelope.item.execute(envelope.admission).await;
        }
        for envelope in self.terminal {
            envelope.item.execute(envelope.admission).await;
        }
    }
}

pub(super) struct LifecycleSubmissionDispatcher {
    shards: Vec<LifecycleSubmissionShard>,
    pub(super) state: Arc<LifecycleSubmissionState>,
}

impl std::fmt::Debug for LifecycleSubmissionDispatcher {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LifecycleSubmissionDispatcher")
            .field("capacity", &self.state.capacity)
            .field("workers", &self.state.workers)
            .field("pending", &self.state.pending.load(Ordering::Acquire))
            .finish_non_exhaustive()
    }
}

impl LifecycleSubmissionDispatcher {
    pub(super) fn disabled() -> Arc<Self> {
        Arc::new(Self {
            shards: Vec::new(),
            state: Arc::new(LifecycleSubmissionState::default()),
        })
    }

    pub(super) fn spawn(config: &UsageRuntimeConfig, tasks: &UsageBackgroundTasks) -> Arc<Self> {
        if !config.enabled {
            return Self::disabled();
        }
        let capacity = config
            .enqueue_retry_buffer_capacity
            .clamp(1, LIFECYCLE_SUBMISSION_MAX_BUFFER);
        let workers = config
            .worker_record_concurrency_limit
            .unwrap_or(config.enqueue_retry_workers)
            .clamp(1, LIFECYCLE_SUBMISSION_MAX_WORKERS)
            .min(capacity);
        let state = Arc::new(LifecycleSubmissionState::new(capacity, workers));
        let mut shards = Vec::with_capacity(workers);
        for _ in 0..workers {
            let (sender, receiver) = mpsc::unbounded_channel();
            let slots = Arc::new(StdMutex::new(HashMap::new()));
            tasks.spawn(run_lifecycle_submission_worker(
                receiver,
                Arc::clone(&slots),
                Arc::clone(&state),
            ));
            shards.push(LifecycleSubmissionShard {
                sender,
                slots,
                fallback_running: Arc::new(AtomicBool::new(false)),
            });
        }
        Arc::new(Self { shards, state })
    }

    pub(super) fn dispatch(&self, item: Box<dyn LifecycleSubmissionItem>) -> bool {
        if self.shards.is_empty() {
            return false;
        }
        let Some(admission) = self.state.try_admit() else {
            let overflow = self.state.overflow_total.fetch_add(1, Ordering::AcqRel) + 1;
            if should_log_usage_retry_counter(overflow) {
                warn!(
                    event_name = "usage_lifecycle_submission_overflow",
                    log_type = "event",
                    request_id = item.request_id(),
                    dispatcher_capacity = self.state.capacity,
                    dispatcher_workers = self.state.workers,
                    overflow_total = overflow,
                    fallback = "drop_intermediate_only",
                    "usage lifecycle handoff reached its hard capacity"
                );
            }
            return false;
        };
        self.dispatch_admitted(item, admission);
        true
    }

    pub(super) async fn dispatch_terminal(&self, item: Box<dyn LifecycleSubmissionItem>) -> bool {
        if self.shards.is_empty() {
            return false;
        }
        let Some(admission) = self.state.admit().await else {
            return false;
        };
        self.dispatch_admitted(item, admission);
        true
    }

    fn dispatch_admitted(
        &self,
        item: Box<dyn LifecycleSubmissionItem>,
        admission: LifecycleAdmissionPermit,
    ) {
        let request_id = item.request_id().to_string();
        let shard_index = retry_worker_index(&request_id, self.shards.len());
        let shard = &self.shards[shard_index];
        let envelope = LifecycleSubmissionEnvelope { item, admission };
        let mut slots = shard
            .slots
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(slot) = slots.get_mut(&request_id) {
            if slot.insert(envelope) {
                self.state.record_coalesced();
            }
            return;
        }
        let mut slot = LifecycleSubmissionSlot::default();
        slot.insert(envelope);
        slots.insert(request_id.clone(), slot);
        drop(slots);

        self.state.record_enqueued();

        if shard.sender.send(request_id.clone()).is_err() {
            let overflow = self.state.overflow_total.fetch_add(1, Ordering::AcqRel) + 1;
            warn!(
                event_name = "usage_lifecycle_submission_worker_unavailable",
                log_type = "event",
                request_id,
                dispatcher_workers = self.state.workers,
                overflow_total = overflow,
                fallback = "single_ordered_shard_drainer",
                "usage lifecycle ordered worker is unavailable; draining preserved events serially"
            );
            schedule_lifecycle_submission_fallback(
                Arc::clone(&shard.slots),
                Arc::clone(&shard.fallback_running),
                Arc::clone(&self.state),
            );
        }
    }
}

async fn run_lifecycle_submission_worker(
    mut receiver: mpsc::UnboundedReceiver<String>,
    slots: Arc<StdMutex<HashMap<String, LifecycleSubmissionSlot>>>,
    state: Arc<LifecycleSubmissionState>,
) {
    while let Some(request_id) = receiver.recv().await {
        let slot = slots
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&request_id);
        if let Some(slot) = slot {
            let result = spawn_on_usage_background_runtime(slot.execute()).await;
            if let Err(err) = result {
                warn!(
                    event_name = "usage_lifecycle_submission_item_panicked",
                    log_type = "ops",
                    request_id,
                    error = %err,
                    fallback = "drop_current_slot",
                    "usage lifecycle submission item panicked; dropping the current slot"
                );
                state.record_processed();
                continue;
            }
        }
        state.record_processed();
    }
}

fn schedule_lifecycle_submission_fallback(
    slots: Arc<StdMutex<HashMap<String, LifecycleSubmissionSlot>>>,
    running: Arc<AtomicBool>,
    state: Arc<LifecycleSubmissionState>,
) {
    if running.swap(true, Ordering::AcqRel) {
        return;
    }
    spawn_on_usage_background_runtime(async move {
        loop {
            let next = {
                let mut slots = slots
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let request_id = slots.keys().next().cloned();
                request_id
                    .and_then(|request_id| slots.remove(&request_id).map(|slot| (request_id, slot)))
            };
            let Some((request_id, slot)) = next else {
                running.store(false, Ordering::Release);
                let has_more = !slots
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .is_empty();
                if has_more
                    && running
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                {
                    continue;
                }
                return;
            };
            match spawn_on_usage_background_runtime(slot.execute()).await {
                Ok(()) => state.record_processed(),
                Err(err) => {
                    warn!(
                        event_name = "usage_lifecycle_submission_fallback_item_panicked",
                        log_type = "ops",
                        request_id,
                        error = %err,
                        fallback = "drop_current_slot",
                        "usage lifecycle fallback item panicked; dropping the current slot"
                    );
                    state.record_processed();
                }
            }
        }
    });
}
