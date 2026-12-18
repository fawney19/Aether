//! Acquire, renew, and release an administrative lease, including on cancellation.
//! Callers own the key, timeout policy and user-visible error mapping.
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use aether_runtime_state::{RuntimeLockLease, RuntimeState};
use tokio::time::MissedTickBehavior;

use crate::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AdminLeaseError {
    Conflict,
    Unavailable,
    Lost,
}

pub(crate) async fn acquire_admin_lease(
    app: &AppState,
    key: &str,
    ttl: Duration,
) -> Result<RuntimeLockLease, AdminLeaseError> {
    match app
        .runtime_state()
        .lock_try_acquire(key, app.tunnel.local_instance_id(), ttl)
        .await
    {
        Ok(Some(lease)) => Ok(lease),
        Ok(None) => Err(AdminLeaseError::Conflict),
        Err(error) => {
            tracing::warn!(error = %error, lock_key = key, "admin lease acquisition failed");
            Err(AdminLeaseError::Unavailable)
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum LeaseOutcome<T> {
    OperationCompleted(T),
    LeaseLost,
}

#[derive(Debug, PartialEq, Eq)]
enum RenewalFailure<E> {
    Lost,
    Backend(E),
}

struct AdminLeaseGuard {
    runtime_state: Arc<RuntimeState>,
    lease: Option<RuntimeLockLease>,
}

impl AdminLeaseGuard {
    fn new(app: &AppState, lease: RuntimeLockLease) -> Self {
        Self {
            runtime_state: app.runtime_state.clone(),
            lease: Some(lease),
        }
    }

    fn lease(&self) -> &RuntimeLockLease {
        self.lease
            .as_ref()
            .expect("admin lease guard must own a lease")
    }

    async fn release(&mut self) -> Result<(), AdminLeaseError> {
        let Some(lease) = self.lease.clone() else {
            return Ok(());
        };
        match self.runtime_state.lock_release(&lease).await {
            Ok(true) => {
                self.lease.take();
                Ok(())
            }
            Ok(false) => {
                tracing::warn!(
                    lock_key = %lease.key,
                    "admin lease was no longer owned during release"
                );
                self.lease.take();
                Err(AdminLeaseError::Lost)
            }
            Err(error) => {
                tracing::warn!(error = %error, lock_key = %lease.key, "admin lease release failed");
                // Keep the lease in the guard so Drop can make one best-effort retry.
                Err(AdminLeaseError::Lost)
            }
        }
    }
}

impl Drop for AdminLeaseGuard {
    fn drop(&mut self) {
        let Some(lease) = self.lease.take() else {
            return;
        };
        let runtime_state = self.runtime_state.clone();
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        drop(handle.spawn(async move {
            match runtime_state.lock_release(&lease).await {
                Ok(true) => {}
                Ok(false) => tracing::warn!(
                    lock_key = %lease.key,
                    "admin lease was no longer owned during asynchronous release"
                ),
                Err(error) => {
                    tracing::warn!(
                        error = %error,
                        lock_key = %lease.key,
                        "admin lease asynchronous release failed"
                    );
                }
            }
        }));
    }
}

fn require_renewal<E>(result: Result<bool, E>) -> Result<(), RenewalFailure<E>> {
    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err(RenewalFailure::Lost),
        Err(error) => Err(RenewalFailure::Backend(error)),
    }
}

async fn wait_for_lease_loss(
    runtime_state: Arc<RuntimeState>,
    lease: RuntimeLockLease,
    ttl: Duration,
    interval: Duration,
) {
    let mut heartbeat = tokio::time::interval(interval);
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    heartbeat.tick().await;
    loop {
        heartbeat.tick().await;
        match require_renewal(runtime_state.lock_renew(&lease, ttl).await) {
            Ok(()) => {}
            Err(RenewalFailure::Lost) => {
                tracing::warn!(
                    lock_key = %lease.key,
                    fencing_token = lease.fencing_token,
                    "admin lease is no longer owned; cancelling the operation"
                );
                return;
            }
            Err(RenewalFailure::Backend(error)) => {
                tracing::warn!(
                    error = %error,
                    lock_key = %lease.key,
                    fencing_token = lease.fencing_token,
                    "admin lease renewal failed; cancelling the operation"
                );
                return;
            }
        }
    }
}

async fn race_with_lease_loss<F, L, T>(operation: F, lease_loss: L) -> LeaseOutcome<T>
where
    F: Future<Output = T>,
    L: Future<Output = ()>,
{
    tokio::pin!(operation);
    tokio::pin!(lease_loss);
    tokio::select! {
        biased;
        _ = &mut lease_loss => LeaseOutcome::LeaseLost,
        result = &mut operation => LeaseOutcome::OperationCompleted(result),
    }
}

pub(crate) async fn execute_under_admin_lease<F, T>(
    app: &AppState,
    lease: RuntimeLockLease,
    ttl: Duration,
    interval: Duration,
    operation: F,
) -> Result<T, AdminLeaseError>
where
    F: Future<Output = T>,
{
    let mut guard = AdminLeaseGuard::new(app, lease);
    let lease_loss = wait_for_lease_loss(
        guard.runtime_state.clone(),
        guard.lease().clone(),
        ttl,
        interval,
    );

    match race_with_lease_loss(Box::pin(operation), lease_loss).await {
        LeaseOutcome::OperationCompleted(result) => {
            guard.release().await?;
            Ok(result)
        }
        LeaseOutcome::LeaseLost => Err(AdminLeaseError::Lost),
    }
}

#[cfg(test)]
mod tests;
