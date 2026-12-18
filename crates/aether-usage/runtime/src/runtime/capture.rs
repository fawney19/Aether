//! Apply body capture policy and preserve pricing facts before dropping payloads.

use super::{UsageBodyCapturePolicy, UsageRuntime, UsageRuntimeAccess};
use crate::{apply_usage_body_capture_policy_to_event, UsageEvent};
use aether_data_contracts::DataLayerError;
pub(super) use aether_usage_contracts::capture::prepare_event_capture_memory;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::warn;

const USAGE_BODY_CAPTURE_POLICY_CACHE_TTL: Duration = Duration::from_secs(30);
const USAGE_BODY_CAPTURE_POLICY_ERROR_CACHE_TTL: Duration = Duration::from_secs(1);

impl UsageRuntime {
    pub(super) async fn apply_body_capture_policy_from_data<T>(
        &self,
        data: &T,
        event: &mut UsageEvent,
    ) where
        T: UsageRuntimeAccess,
    {
        self.apply_body_capture_policy_with_budget(
            data,
            event,
            crate::event_capture_budget::shared_capture_memory_budget(),
        )
        .await;
    }

    pub(super) async fn apply_body_capture_policy_with_budget<T>(
        &self,
        data: &T,
        event: &mut UsageEvent,
        budget: Arc<crate::event_capture_budget::EventCaptureMemoryBudget>,
    ) where
        T: UsageRuntimeAccess,
    {
        // A slow policy read must not retain unbudgeted JSON in mutex waiters.
        // Denied captures count even when the eventual Basic policy disables them.
        prepare_event_capture_memory(event, Arc::clone(&budget));
        match self.cached_body_capture_policy(data).await {
            Ok(policy) => apply_usage_body_capture_policy_to_event(policy, event),
            Err(err) => {
                warn!(
                    event_name = "usage_body_capture_policy_read_failed",
                    log_type = "event",
                    request_id = %event.request_id,
                    fallback = "basic",
                    error = %err,
                    "usage runtime failed to read body capture policy; disabling body capture"
                );
                apply_usage_body_capture_policy_to_event(UsageBodyCapturePolicy::default(), event);
            }
        }
        event.data.apply_capture_memory_budget(budget);
    }

    pub async fn body_capture_policy_for<T>(
        &self,
        data: &T,
    ) -> Result<UsageBodyCapturePolicy, DataLayerError>
    where
        T: UsageRuntimeAccess,
    {
        self.cached_body_capture_policy(data).await
    }

    async fn cached_body_capture_policy<T>(
        &self,
        data: &T,
    ) -> Result<UsageBodyCapturePolicy, DataLayerError>
    where
        T: UsageRuntimeAccess,
    {
        let mut cache = self.body_policy_cache.lock().await;
        if let Some(entry) = cache.as_ref() {
            if entry.cached_at.elapsed() <= entry.ttl {
                return match entry.source {
                    UsageBodyCapturePolicyCacheSource::Loaded => Ok(entry.policy),
                    UsageBodyCapturePolicyCacheSource::FallbackAfterError => {
                        Ok(UsageBodyCapturePolicy::default())
                    }
                };
            }
        }
        match data.body_capture_policy().await {
            Ok(policy) => {
                *cache = Some(UsageBodyCapturePolicyCacheEntry::loaded(policy));
                Ok(policy)
            }
            Err(err) => {
                *cache = Some(UsageBodyCapturePolicyCacheEntry::fallback_after_error());
                Err(err)
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct UsageBodyCapturePolicyCacheEntry {
    cached_at: Instant,
    ttl: Duration,
    policy: UsageBodyCapturePolicy,
    source: UsageBodyCapturePolicyCacheSource,
}

impl UsageBodyCapturePolicyCacheEntry {
    fn loaded(policy: UsageBodyCapturePolicy) -> Self {
        Self {
            cached_at: Instant::now(),
            ttl: USAGE_BODY_CAPTURE_POLICY_CACHE_TTL,
            policy,
            source: UsageBodyCapturePolicyCacheSource::Loaded,
        }
    }

    fn fallback_after_error() -> Self {
        Self {
            cached_at: Instant::now(),
            ttl: USAGE_BODY_CAPTURE_POLICY_ERROR_CACHE_TTL,
            policy: UsageBodyCapturePolicy::default(),
            source: UsageBodyCapturePolicyCacheSource::FallbackAfterError,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UsageBodyCapturePolicyCacheSource {
    Loaded,
    FallbackAfterError,
}
