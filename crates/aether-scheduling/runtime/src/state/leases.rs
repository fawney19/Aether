use aether_runtime_state::{DataLayerError, RuntimeLockLease, RuntimeState};

pub async fn release_provider_pool_key_lease(
    runtime: &RuntimeState,
    lease: &RuntimeLockLease,
) -> Result<bool, DataLayerError> {
    runtime.lock_release(lease).await
}
