use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

struct DropProbe(Arc<AtomicUsize>);

impl Drop for DropProbe {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn dropping_a_planning_waiter_detaches_the_owner_and_drops_its_output() {
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let dropped = Arc::new(AtomicUsize::new(0));
    let task_started = Arc::clone(&started);
    let task_release = Arc::clone(&release);
    let task_dropped = Arc::clone(&dropped);
    let owner = tokio::spawn(async move {
        task_started.notify_one();
        task_release.notified().await;
        DropProbe(task_dropped)
    });
    started.notified().await;

    let waiter = tokio::spawn(async move {
        let _ = owner.await;
    });
    waiter.abort();
    let _ = waiter.await;
    release.notify_one();

    tokio::time::timeout(Duration::from_secs(1), async {
        while dropped.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("detached owner output should be dropped after it finishes");
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn planning_owner_deadline_drops_stalled_work_and_its_guards() {
    let dropped = Arc::new(AtomicUsize::new(0));
    let task_dropped = Arc::clone(&dropped);
    let planning = async move {
        let _probe = DropProbe(task_dropped);
        std::future::pending::<()>().await;
    };

    let result = super::await_owned_planning_deadline(planning, Duration::from_millis(20)).await;

    assert!(
        result.is_err(),
        "stalled planning must hit its owner deadline"
    );
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
}
