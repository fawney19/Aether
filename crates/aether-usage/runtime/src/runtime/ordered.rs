//! Serialize lifecycle items by request and release admission on completion.

use super::pending::PendingPersistenceJob;
use super::submission::LifecycleAdmissionPermit;
use super::terminal_seed::LifecycleTerminalUsageSeed;
use super::terminal_worker::{
    execute_terminal_item_isolated, TerminalExecutionBarrierItem, TerminalExecutionDispatcher,
    TerminalExecutionJob, TerminalExecutionPayload,
};
use super::{UsageRuntime, UsageRuntimeAccess};
use crate::executor::spawn_on_usage_background_runtime;
use crate::shutdown::UsageBackgroundTasks;
use crate::{UsageEvent, UsageRuntimeConfig};
use std::collections::{HashMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex, Weak};
use std::time::Duration;
use tracing::warn;

pub(super) const ORDERED_INTERMEDIATE_RETRIES_BEFORE_DEGRADE: u64 = 3;

pub(super) enum OrderedLifecyclePayload {
    Pending {
        event: UsageEvent,
    },
    Streaming {
        event: UsageEvent,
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

pub(super) trait OrderedLifecycleItem: Send {
    fn request_id(&self) -> &str;
    fn start(self: Box<Self>, completion: OrderedLifecycleCompletion);
}

pub(super) struct OrderedLifecycleJob<T> {
    pub(super) runtime: UsageRuntime,
    pub(super) data: T,
    pub(super) request_id: String,
    pub(super) payload: OrderedLifecyclePayload,
}

impl<T> OrderedLifecycleItem for OrderedLifecycleJob<T>
where
    T: UsageRuntimeAccess + Clone + 'static,
{
    fn request_id(&self) -> &str {
        &self.request_id
    }

    fn start(self: Box<Self>, ordered_completion: OrderedLifecycleCompletion) {
        let Self {
            runtime,
            data,
            request_id,
            payload,
        } = *self;
        match payload {
            OrderedLifecyclePayload::Pending { event } => {
                if data.has_usage_writer() {
                    let pending_persistence = Arc::clone(&runtime.pending_persistence);
                    pending_persistence.dispatch(Box::new(PendingPersistenceJob {
                        runtime,
                        data,
                        event,
                        request_id,
                        ordered_completion,
                    }));
                } else {
                    spawn_on_usage_background_runtime(async move {
                        runtime.enqueue_or_write_lifecycle(&data, event).await;
                        ordered_completion.complete();
                    });
                }
            }
            OrderedLifecyclePayload::Streaming { event }
                if event.data.first_byte_time_ms.is_some() =>
            {
                spawn_on_usage_background_runtime(async move {
                    runtime
                        .enqueue_first_byte_lifecycle_event_inner(
                            &data,
                            event,
                            false,
                            Some(ordered_completion),
                        )
                        .await;
                });
            }
            OrderedLifecyclePayload::Streaming { event } => {
                spawn_on_usage_background_runtime(async move {
                    if data.has_usage_writer() {
                        let _ = runtime
                            .persist_ordered_lifecycle_event(&data, &event, "streaming")
                            .await;
                    } else {
                        runtime.enqueue_or_write_lifecycle(&data, event).await;
                    }
                    ordered_completion.complete();
                });
            }
            OrderedLifecyclePayload::TerminalSeed {
                seed,
                observed_at_unix_ms,
            } => {
                let pending_guard = runtime.terminal_submission_state.register_pending();
                let terminal_execution = Arc::clone(&runtime.terminal_execution);
                let item = Box::new(TerminalExecutionJob {
                    runtime,
                    data,
                    request_id,
                    payload: TerminalExecutionPayload::Seed {
                        seed,
                        observed_at_unix_ms,
                    },
                    pending_guard,
                    ordered_completion,
                });
                match terminal_execution.dispatch_ordered_now(item) {
                    Ok(()) => {}
                    Err(item) => {
                        spawn_on_usage_background_runtime(async move {
                            execute_terminal_item_isolated(item, "ordered_direct_fallback").await;
                        });
                    }
                }
            }
            OrderedLifecyclePayload::Terminal {
                event,
                direct,
                completion,
            } => {
                let pending_guard = runtime.terminal_submission_state.register_pending();
                let terminal_execution = Arc::clone(&runtime.terminal_execution);
                let item = Box::new(TerminalExecutionJob {
                    runtime,
                    data,
                    request_id,
                    payload: TerminalExecutionPayload::Event {
                        event,
                        direct,
                        completion,
                    },
                    pending_guard,
                    ordered_completion,
                });
                match terminal_execution.dispatch_ordered_now(item) {
                    Ok(()) => {}
                    Err(item) => {
                        spawn_on_usage_background_runtime(async move {
                            execute_terminal_item_isolated(item, "ordered_direct_fallback").await;
                        });
                    }
                }
            }
        }
    }
}

pub(super) struct OrderedLifecycleBarrierItem {
    pub(super) request_id: String,
    pub(super) completion: tokio::sync::oneshot::Sender<OrderedLifecycleCompletion>,
}

impl OrderedLifecycleItem for OrderedLifecycleBarrierItem {
    fn request_id(&self) -> &str {
        &self.request_id
    }

    fn start(self: Box<Self>, ordered_completion: OrderedLifecycleCompletion) {
        let Self {
            request_id,
            completion,
        } = *self;
        let dispatcher = ordered_completion.terminal_execution();
        let item = Box::new(TerminalExecutionBarrierItem {
            request_id,
            completion,
            ordered_completion,
        });
        match dispatcher.dispatch_ordered_now(item) {
            Ok(()) => {}
            Err(item) => {
                spawn_on_usage_background_runtime(async move {
                    execute_terminal_item_isolated(item, "barrier_direct_fallback").await;
                });
            }
        }
    }
}

/// A deterministic build failure still enters the ordered dispatcher, then releases its
/// admission through the completion guard without persisting a malformed phase.
pub(super) struct OrderedLifecycleDegradedItem {
    pub(super) request_id: String,
}

impl OrderedLifecycleItem for OrderedLifecycleDegradedItem {
    fn request_id(&self) -> &str {
        &self.request_id
    }

    fn start(self: Box<Self>, _completion: OrderedLifecycleCompletion) {}
}

#[derive(Debug, Default)]
pub(super) struct OrderedLifecycleState {
    pub(super) pending: AtomicUsize,
    pub(super) max_pending: AtomicUsize,
}

impl OrderedLifecycleState {
    pub(super) fn record_dispatched(&self) {
        let pending = self.pending.fetch_add(1, Ordering::AcqRel) + 1;
        self.max_pending.fetch_max(pending, Ordering::AcqRel);
    }

    pub(super) fn record_finished(&self) {
        self.pending.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Default)]
pub(super) struct OrderedLifecycleQueues {
    active: HashMap<String, LifecycleAdmissionPermit>,
    queued: HashMap<String, VecDeque<OrderedLifecycleEnvelope>>,
    ready: VecDeque<OrderedLifecycleEnvelope>,
}

struct OrderedLifecycleEnvelope {
    item: Box<dyn OrderedLifecycleItem>,
    admission: LifecycleAdmissionPermit,
}

pub(super) struct OrderedLifecycleCore {
    pub(super) queues: StdMutex<OrderedLifecycleQueues>,
    pub(super) notify: tokio::sync::Notify,
    pub(super) state: Arc<OrderedLifecycleState>,
    pub(super) terminal_execution: Arc<TerminalExecutionDispatcher>,
}

pub(super) struct OrderedLifecycleCompletion {
    pub(super) request_id: String,
    pub(super) core: Arc<OrderedLifecycleCore>,
    pub(super) completed: bool,
}

impl OrderedLifecycleCompletion {
    pub(super) fn terminal_execution(&self) -> Arc<TerminalExecutionDispatcher> {
        Arc::clone(&self.core.terminal_execution)
    }

    pub(super) fn complete(mut self) {
        self.finish();
        self.completed = true;
    }

    pub(super) fn finish(&mut self) {
        let mut queues = self
            .core
            .queues
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if queues.active.remove(&self.request_id).is_none() {
            warn!(
                event_name = "usage_ordered_lifecycle_duplicate_completion",
                log_type = "ops",
                request_id = %self.request_id,
                "usage ordered lifecycle received an unexpected duplicate completion"
            );
            return;
        }
        self.core.state.record_finished();
        let next = queues
            .queued
            .get_mut(&self.request_id)
            .and_then(VecDeque::pop_front);
        if let Some(next) = next {
            queues
                .active
                .insert(self.request_id.clone(), Arc::clone(&next.admission));
            queues.ready.push_back(next);
        } else {
            queues.queued.remove(&self.request_id);
        }
        drop(queues);
        self.core.notify.notify_one();
    }
}

impl Drop for OrderedLifecycleCompletion {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        warn!(
            event_name = "usage_ordered_lifecycle_degraded_completion",
            log_type = "ops",
            request_id = %self.request_id,
            fallback = "advance_after_failed_intermediate",
            "usage ordered lifecycle item ended without explicit completion"
        );
        self.finish();
    }
}

pub(super) struct OrderedLifecycleDispatcher {
    pub(super) core: Arc<OrderedLifecycleCore>,
}

impl std::fmt::Debug for OrderedLifecycleDispatcher {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OrderedLifecycleDispatcher")
            .field("pending", &self.core.state.pending.load(Ordering::Acquire))
            .finish_non_exhaustive()
    }
}

impl OrderedLifecycleDispatcher {
    pub(super) fn disabled(terminal_execution: Arc<TerminalExecutionDispatcher>) -> Arc<Self> {
        Arc::new(Self {
            core: Arc::new(OrderedLifecycleCore {
                queues: StdMutex::new(OrderedLifecycleQueues::default()),
                notify: tokio::sync::Notify::new(),
                state: Arc::new(OrderedLifecycleState::default()),
                terminal_execution,
            }),
        })
    }

    pub(super) fn spawn(
        config: &UsageRuntimeConfig,
        terminal_execution: Arc<TerminalExecutionDispatcher>,
        tasks: &UsageBackgroundTasks,
    ) -> Arc<Self> {
        let dispatcher = Self::disabled(terminal_execution);
        if config.enabled {
            tasks.spawn(run_ordered_lifecycle_dispatcher(Arc::downgrade(
                &dispatcher.core,
            )));
        }
        dispatcher
    }

    pub(super) fn dispatch(
        &self,
        item: Box<dyn OrderedLifecycleItem>,
        admission: LifecycleAdmissionPermit,
    ) {
        let request_id = item.request_id().to_string();
        let envelope = OrderedLifecycleEnvelope { item, admission };
        self.core.state.record_dispatched();
        let mut queues = self
            .core
            .queues
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !queues.active.contains_key(&request_id) {
            queues
                .active
                .insert(request_id.clone(), Arc::clone(&envelope.admission));
            queues.ready.push_back(envelope);
        } else {
            queues
                .queued
                .entry(request_id)
                .or_default()
                .push_back(envelope);
        }
        drop(queues);
        self.core.notify.notify_one();
    }
}

async fn run_ordered_lifecycle_dispatcher(core: Weak<OrderedLifecycleCore>) {
    loop {
        let Some(core) = core.upgrade() else {
            return;
        };
        let ready = {
            let mut queues = core
                .queues
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            queues.ready.drain(..).collect::<Vec<_>>()
        };
        if ready.is_empty() {
            if Arc::strong_count(&core) == 1 {
                return;
            }
            let _ = tokio::time::timeout(Duration::from_secs(1), core.notify.notified()).await;
            continue;
        }
        for envelope in ready {
            let request_id = envelope.item.request_id().to_string();
            let completion = OrderedLifecycleCompletion {
                request_id: request_id.clone(),
                core: Arc::clone(&core),
                completed: false,
            };
            if catch_unwind(AssertUnwindSafe(|| envelope.item.start(completion))).is_err() {
                warn!(
                    event_name = "usage_ordered_lifecycle_start_panicked",
                    log_type = "ops",
                    request_id,
                    fallback = "advance_after_panicked_handoff",
                    "usage ordered lifecycle item panicked during handoff; releasing its admission"
                );
            }
        }
    }
}
