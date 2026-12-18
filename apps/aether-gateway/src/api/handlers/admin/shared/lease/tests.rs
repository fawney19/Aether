use super::*;
use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, Ordering};

struct DropSignal(Arc<AtomicBool>);

impl Drop for DropSignal {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[test]
fn admin_lease_renewal_requires_current_ownership() {
    assert_eq!(require_renewal::<Infallible>(Ok(true)), Ok(()));
    assert_eq!(
        require_renewal::<Infallible>(Ok(false)),
        Err(RenewalFailure::Lost)
    );
    assert_eq!(
        require_renewal(Err("redis unavailable")),
        Err(RenewalFailure::Backend("redis unavailable"))
    );
}

#[tokio::test]
async fn admin_operation_is_cancelled_when_lease_is_lost() {
    let dropped = Arc::new(AtomicBool::new(false));
    let operation_dropped = dropped.clone();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let operation = async move {
        let _drop_signal = DropSignal(operation_dropped);
        let _ = started_tx.send(());
        std::future::pending::<()>().await;
    };
    let lease_loss = async move {
        started_rx
            .await
            .expect("operation should be polled before reporting lease loss");
    };

    let outcome = race_with_lease_loss(operation, lease_loss).await;

    assert_eq!(outcome, LeaseOutcome::LeaseLost);
    assert!(dropped.load(Ordering::SeqCst));
}
