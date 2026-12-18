pub(crate) use super::super::shared::lease::AdminLeaseError as AdminSystemImportLockError;
use super::super::shared::lease::{acquire_admin_lease, execute_under_admin_lease};
use crate::AppState;
use aether_runtime_state::RuntimeLockLease;
use std::future::Future;
use std::time::Duration;

const ADMIN_SYSTEM_IMPORT_LOCK_KEY: &str = "admin:system:import";
const ADMIN_SYSTEM_IMPORT_LOCK_TTL: Duration = Duration::from_secs(60 * 60 * 6);
const ADMIN_SYSTEM_IMPORT_LOCK_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(60 * 5);

pub(crate) async fn try_acquire_admin_system_import_lease(
    app: &AppState,
) -> Result<RuntimeLockLease, AdminSystemImportLockError> {
    acquire_admin_lease(
        app,
        ADMIN_SYSTEM_IMPORT_LOCK_KEY,
        ADMIN_SYSTEM_IMPORT_LOCK_TTL,
    )
    .await
}

pub(crate) async fn release_admin_system_import_lease(app: &AppState, lock: &RuntimeLockLease) {
    match app.runtime_state().lock_release(lock).await {
        Ok(true) => {}
        Ok(false) => tracing::warn!(
            lock_key = %lock.key,
            "admin system import lock was no longer owned during release"
        ),
        Err(error) => {
            tracing::warn!(error = %error, "admin system import lock release failed");
        }
    }
}

pub(crate) async fn execute_admin_system_import_exclusively<F, T>(
    app: &AppState,
    operation: F,
) -> Result<T, AdminSystemImportLockError>
where
    F: Future<Output = T>,
{
    let lease = try_acquire_admin_system_import_lease(app).await?;
    execute_under_admin_lease(
        app,
        lease,
        ADMIN_SYSTEM_IMPORT_LOCK_TTL,
        ADMIN_SYSTEM_IMPORT_LOCK_HEARTBEAT_INTERVAL,
        operation,
    )
    .await
}

#[cfg(test)]
mod tests;
