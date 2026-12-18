use super::{
    admin_provider_oauth_device_poll_lock_key,
    ensure_admin_provider_oauth_device_poll_lease_renewed, prefer_lease_loss,
    AdminProviderOAuthDevicePollLeaseFailure,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::task::{Context, Poll};

struct ReadyOperation {
    polled: Arc<AtomicBool>,
    dropped: Arc<AtomicBool>,
}

impl Future for ReadyOperation {
    type Output = &'static str;

    fn poll(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        self.polled.store(true, Ordering::Release);
        Poll::Ready("must not be published")
    }
}

impl Drop for ReadyOperation {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::Release);
    }
}

#[test]
fn device_poll_lease_lock_key_hashes_session_id() {
    let session_id = "secret-device-session";
    let first = admin_provider_oauth_device_poll_lock_key(session_id);
    let second = admin_provider_oauth_device_poll_lock_key(session_id);

    assert_eq!(first, second);
    assert!(!first.contains(session_id));
}

#[test]
fn device_poll_lease_renew_false_fails_closed() {
    assert_eq!(
        ensure_admin_provider_oauth_device_poll_lease_renewed(false),
        Err(AdminProviderOAuthDevicePollLeaseFailure::Lost)
    );
    assert!(ensure_admin_provider_oauth_device_poll_lease_renewed(true).is_ok());
}

#[tokio::test]
async fn device_poll_lease_loss_future_has_priority_and_cancels_operation() {
    let polled = Arc::new(AtomicBool::new(false));
    let dropped = Arc::new(AtomicBool::new(false));
    let operation = ReadyOperation {
        polled: Arc::clone(&polled),
        dropped: Arc::clone(&dropped),
    };

    let result = prefer_lease_loss(
        operation,
        std::future::ready(AdminProviderOAuthDevicePollLeaseFailure::Lost),
    )
    .await;

    assert_eq!(result, Err(AdminProviderOAuthDevicePollLeaseFailure::Lost));
    assert!(!polled.load(Ordering::Acquire));
    assert!(dropped.load(Ordering::Acquire));
}
