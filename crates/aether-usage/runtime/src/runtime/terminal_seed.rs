//! Hold the capture budget while building terminal events off the request task.

use super::capture::prepare_event_capture_memory;
use super::join_error_to_data_layer;
use crate::event_capture_budget::{
    json_heap_estimate, EventCaptureMemoryBudget, UsageEventCaptureRetention,
};
use crate::{
    build_stream_terminal_usage_seed, build_sync_terminal_usage_seed,
    build_terminal_usage_event_from_seed, StreamTerminalUsagePayloadSeed,
    SyncTerminalUsagePayloadSeed, TerminalUsageContextSeed, UsageEvent,
};
use aether_data_contracts::DataLayerError;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;
use tracing::warn;

pub(super) enum LifecycleTerminalUsageSeed {
    Sync {
        context: TerminalUsageContextSeed,
        payload: SyncTerminalUsagePayloadSeed,
        capture: Option<TerminalSeedCaptureRetention>,
    },
    Stream {
        context: TerminalUsageContextSeed,
        payload: StreamTerminalUsagePayloadSeed,
        cancelled: bool,
        capture: Option<TerminalSeedCaptureRetention>,
    },
    Prepared {
        kind: TerminalSeedKind,
        result: Result<UsageEvent, DataLayerError>,
    },
    #[cfg(test)]
    BlockedBuild {
        event: UsageEvent,
        started: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
    },
}

#[derive(Clone, Copy)]
pub(super) enum TerminalSeedKind {
    Sync,
    Stream,
}

pub(super) struct TerminalSeedCaptureRetention {
    budget: Arc<EventCaptureMemoryBudget>,
    retention: UsageEventCaptureRetention,
}

impl TerminalSeedCaptureRetention {
    pub(super) fn try_reserve(
        bodies: [Option<&serde_json::Value>; 4],
        budget: Arc<EventCaptureMemoryBudget>,
    ) -> Option<Self> {
        let bytes = bodies.into_iter().flatten().fold(0usize, |bytes, body| {
            bytes
                .saturating_add(std::mem::size_of::<serde_json::Value>())
                .saturating_add(json_heap_estimate(body))
        });
        let mut retention = UsageEventCaptureRetention::default();
        retention
            .reserve(Arc::clone(&budget), bytes)
            .then_some(Self { budget, retention })
    }

    fn attach(self, event: &mut UsageEvent) {
        // The builder moves seed bodies into an unmanaged event. Transfer its existing
        // reservation before resizing so concurrent seeds cannot claim the same bytes.
        event.data.capture_retention = self.retention;
        prepare_event_capture_memory(event, self.budget);
    }
}

impl LifecycleTerminalUsageSeed {
    pub(super) fn prepare_capture_memory(self, budget: Arc<EventCaptureMemoryBudget>) -> Self {
        let (kind, result) = match self {
            Self::Sync {
                context,
                payload,
                capture: None,
            } => {
                let capture = TerminalSeedCaptureRetention::try_reserve(
                    [
                        context.request_body.as_ref(),
                        context.provider_request.as_ref(),
                        payload.provider_response_full.as_ref(),
                        payload.client_response.as_ref(),
                    ],
                    Arc::clone(&budget),
                );
                if capture.is_some() {
                    return Self::Sync {
                        context,
                        payload,
                        capture,
                    };
                }
                (
                    TerminalSeedKind::Sync,
                    catch_unwind(AssertUnwindSafe(|| {
                        build_terminal_usage_event_from_seed(build_sync_terminal_usage_seed(
                            context, payload,
                        ))
                    })),
                )
            }
            Self::Stream {
                context,
                payload,
                cancelled,
                capture: None,
            } => {
                let capture = TerminalSeedCaptureRetention::try_reserve(
                    [
                        context.request_body.as_ref(),
                        context.provider_request.as_ref(),
                        payload.provider_response_full.as_ref(),
                        payload.client_response.as_ref(),
                    ],
                    Arc::clone(&budget),
                );
                if capture.is_some() {
                    return Self::Stream {
                        context,
                        payload,
                        cancelled,
                        capture,
                    };
                }
                (
                    TerminalSeedKind::Stream,
                    catch_unwind(AssertUnwindSafe(|| {
                        build_terminal_usage_event_from_seed(build_stream_terminal_usage_seed(
                            context, payload, cancelled,
                        ))
                    })),
                )
            }
            prepared => return prepared,
        };
        // These seeds still contain token fallbacks, image estimates and terminal
        // evidence. Resolve the existing pure builder before discarding diagnostics.
        // Keep failures queued so their ordering and error handling remain unchanged.
        let result = result
            .unwrap_or_else(|_| {
                Err(DataLayerError::UnexpectedValue(
                    "usage builder panicked while preparing capture budget".to_string(),
                ))
            })
            .map(|mut event| {
                prepare_event_capture_memory(&mut event, budget);
                event
            });
        Self::Prepared { kind, result }
    }

    pub(super) async fn build(self, request_id: &str) -> Result<UsageEvent, DataLayerError> {
        let (kind, result) = match self {
            Self::Sync {
                context,
                payload,
                capture,
            } => (
                TerminalSeedKind::Sync,
                build_sync_terminal_usage_event_offthread(context, payload, capture).await,
            ),
            Self::Stream {
                context,
                payload,
                cancelled,
                capture,
            } => (
                TerminalSeedKind::Stream,
                build_stream_terminal_usage_event_offthread(context, payload, cancelled, capture)
                    .await,
            ),
            Self::Prepared { kind, result } => (kind, result),
            #[cfg(test)]
            Self::BlockedBuild {
                event,
                started,
                release,
            } => {
                started.notify_one();
                release.notified().await;
                return Ok(event);
            }
        };
        if let Err(err) = &result {
            match kind {
                TerminalSeedKind::Sync => {
                    warn!(
                        event_name = "usage_sync_terminal_build_failed",
                        log_type = "event",
                        request_id,
                        error = %err,
                        "usage runtime failed to build sync terminal usage event"
                    );
                }
                TerminalSeedKind::Stream => {
                    warn!(
                        event_name = "usage_stream_terminal_build_failed",
                        log_type = "event",
                        request_id,
                        error = %err,
                        "usage runtime failed to build stream terminal usage event"
                    );
                }
            }
        }
        result
    }
}

async fn build_sync_terminal_usage_event_offthread(
    context_seed: TerminalUsageContextSeed,
    payload_seed: SyncTerminalUsagePayloadSeed,
    capture: Option<TerminalSeedCaptureRetention>,
) -> Result<UsageEvent, DataLayerError> {
    build_terminal_usage_event_offthread(capture, move || {
        build_terminal_usage_event_from_seed(build_sync_terminal_usage_seed(
            context_seed,
            payload_seed,
        ))
    })
    .await
}

async fn build_stream_terminal_usage_event_offthread(
    context_seed: TerminalUsageContextSeed,
    payload_seed: StreamTerminalUsagePayloadSeed,
    cancelled: bool,
    capture: Option<TerminalSeedCaptureRetention>,
) -> Result<UsageEvent, DataLayerError> {
    build_terminal_usage_event_offthread(capture, move || {
        build_terminal_usage_event_from_seed(build_stream_terminal_usage_seed(
            context_seed,
            payload_seed,
            cancelled,
        ))
    })
    .await
}

pub(super) async fn build_terminal_usage_event_offthread(
    capture: Option<TerminalSeedCaptureRetention>,
    build: impl FnOnce() -> Result<UsageEvent, DataLayerError> + Send + 'static,
) -> Result<UsageEvent, DataLayerError> {
    tokio::task::spawn_blocking(move || {
        let mut event = build()?;
        if let Some(capture) = capture {
            capture.attach(&mut event);
        }
        Ok(event)
    })
    .await
    .map_err(join_error_to_data_layer)?
}
