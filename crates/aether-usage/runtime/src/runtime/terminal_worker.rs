//! Run terminal items and isolate failures from other requests.

use super::ordered::OrderedLifecycleCompletion;
use super::terminal_limits::TerminalSubmissionPendingGuard;
use super::terminal_seed::LifecycleTerminalUsageSeed;
use super::{TerminalPersistenceOutcome, UsageRuntime, UsageRuntimeAccess};
use crate::executor::spawn_on_usage_background_runtime;
use crate::{UsageEvent, UsageRuntimeConfig};
use async_trait::async_trait;
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
#[cfg(test)]
use tokio::sync::mpsc;
use tracing::warn;

pub(super) enum TerminalExecutionPayload {
    Seed {
        seed: LifecycleTerminalUsageSeed,
        observed_at_unix_ms: u64,
    },
    Event {
        event: UsageEvent,
        direct: bool,
        completion: Option<tokio::sync::oneshot::Sender<()>>,
    },
}

#[async_trait]
pub(super) trait TerminalExecutionItem: Send {
    fn request_id(&self) -> &str;
    async fn execute(self: Box<Self>);
}

pub(super) struct TerminalExecutionBarrierItem {
    pub(super) request_id: String,
    pub(super) completion: tokio::sync::oneshot::Sender<OrderedLifecycleCompletion>,
    pub(super) ordered_completion: OrderedLifecycleCompletion,
}

#[async_trait]
impl TerminalExecutionItem for TerminalExecutionBarrierItem {
    fn request_id(&self) -> &str {
        &self.request_id
    }

    async fn execute(self: Box<Self>) {
        let _ = self.completion.send(self.ordered_completion);
    }
}

pub(super) struct TerminalExecutionJob<T> {
    pub(super) runtime: UsageRuntime,
    pub(super) data: T,
    pub(super) request_id: String,
    pub(super) payload: TerminalExecutionPayload,
    pub(super) pending_guard: TerminalSubmissionPendingGuard,
    pub(super) ordered_completion: OrderedLifecycleCompletion,
}

#[async_trait]
impl<T> TerminalExecutionItem for TerminalExecutionJob<T>
where
    T: UsageRuntimeAccess + Clone + 'static,
{
    fn request_id(&self) -> &str {
        &self.request_id
    }

    async fn execute(self: Box<Self>) {
        let Self {
            runtime,
            data,
            request_id,
            payload,
            pending_guard,
            ordered_completion,
        } = *self;
        let Some(submission_permit) = runtime
            .begin_registered_terminal_submission(&request_id, pending_guard)
            .await
        else {
            return;
        };

        let (event, direct, completion) = match payload {
            TerminalExecutionPayload::Seed {
                seed,
                observed_at_unix_ms,
            } => {
                let Ok(mut event) = seed.build(&request_id).await else {
                    return;
                };
                event.timestamp_ms = observed_at_unix_ms;
                (event, false, None)
            }
            TerminalExecutionPayload::Event {
                event,
                direct,
                completion,
            } => (event, direct, completion),
        };

        let mut event = event;
        runtime
            .apply_body_capture_policy_from_data(&data, &mut event)
            .await;
        let persistence_outcome = runtime
            .persist_ordered_terminal_event(&data, event, direct)
            .await;
        drop(submission_permit);
        if persistence_outcome == TerminalPersistenceOutcome::Failed {
            warn!(
                event_name = "usage_ordered_terminal_persistence_failed",
                log_type = "ops",
                request_id,
                fallback = "advance_after_failed_terminal",
                "ordered terminal persistence failed; releasing its admission so later phases can advance"
            );
            return;
        }
        ordered_completion.complete();
        if let Some(completion) = completion {
            let _ = completion.send(());
        }
    }
}

pub(super) struct TerminalExecutionDispatcher {
    pub(super) enabled: bool,
}

impl std::fmt::Debug for TerminalExecutionDispatcher {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TerminalExecutionDispatcher")
            .field("enabled", &self.enabled)
            .finish()
    }
}

impl TerminalExecutionDispatcher {
    pub(super) fn disabled() -> Arc<Self> {
        Arc::new(Self { enabled: false })
    }

    pub(super) fn spawn(config: &UsageRuntimeConfig) -> Arc<Self> {
        Arc::new(Self {
            enabled: config.enabled,
        })
    }

    /// Per-request order is already enforced by `OrderedLifecycleDispatcher`. Dispatch each
    /// admitted item independently so unrelated request IDs can use the configured terminal
    /// semaphore concurrently without hash-shard head-of-line blocking.
    pub(super) fn dispatch_ordered_now(
        &self,
        item: Box<dyn TerminalExecutionItem>,
    ) -> Result<(), Box<dyn TerminalExecutionItem>> {
        if !self.enabled {
            return Err(item);
        }
        spawn_on_usage_background_runtime(async move {
            execute_terminal_item_isolated(item, "ordered_task").await;
        });
        Ok(())
    }
}

#[cfg(test)]
pub(super) async fn run_terminal_execution_worker(
    mut receiver: mpsc::UnboundedReceiver<Box<dyn TerminalExecutionItem>>,
) {
    while let Some(item) = receiver.recv().await {
        execute_terminal_item_isolated(item, "shard_worker").await;
    }
}

pub(super) async fn execute_terminal_item_isolated(
    item: Box<dyn TerminalExecutionItem>,
    execution_path: &'static str,
) {
    let request_id = item.request_id().to_string();
    if AssertUnwindSafe(item.execute())
        .catch_unwind()
        .await
        .is_err()
    {
        warn!(
            event_name = "usage_terminal_execution_panicked",
            log_type = "ops",
            request_id,
            execution_path,
            fallback = "advance_after_panicked_terminal",
            "usage terminal execution panicked; releasing its admission while the worker continues"
        );
    }
}
