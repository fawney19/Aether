use super::KeyedAsyncLockPool;
use std::sync::Arc;

#[test]
fn reuses_active_key_without_serializing_different_keys() {
    let pool = KeyedAsyncLockPool::default();
    let first = pool.lock_for("request-a");
    let same = pool.lock_for("request-a");
    let different = pool.lock_for("request-b");
    assert!(Arc::ptr_eq(&first.mutex, &same.mutex));
    assert!(!Arc::ptr_eq(&first.mutex, &different.mutex));
    assert_eq!(pool.tracked_keys(), 2);
    drop((first, different));
    assert_eq!(pool.tracked_keys(), 1);
    assert!(Arc::ptr_eq(&same.mutex, &pool.lock_for("request-a").mutex));
    drop(same);
    assert_eq!(pool.tracked_keys(), 0);
}

#[tokio::test]
async fn cancellation_releases_only_the_waiter_and_does_not_split_the_queue() {
    let pool = Arc::new(KeyedAsyncLockPool::default());
    let first = pool.lock_for("owner");
    let guard = first.lock().await;
    let (registered, ready) = tokio::sync::oneshot::channel();
    let task = {
        let pool = Arc::clone(&pool);
        tokio::spawn(async move {
            let waiting = pool.lock_for("owner");
            registered.send(()).unwrap();
            let _guard = waiting.lock().await;
        })
    };
    ready.await.unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    let next = pool.lock_for("owner");
    assert!(next.mutex.try_lock().is_err());
    let other = pool.lock_for("different");
    assert!(other.mutex.try_lock().is_ok());
    drop((guard, other));
    drop(first);
    assert!(next.mutex.try_lock().is_ok());
    drop(next);
    assert_eq!(pool.tracked_keys(), 0);
}

#[test]
fn high_cardinality_burst_leaves_no_idle_keys() {
    let pool = KeyedAsyncLockPool::default();
    let keys: Vec<_> = (0..16_384).map(|i| i.to_string()).collect();
    let handles: Vec<_> = keys.iter().map(|key| pool.lock_for(key)).collect();
    assert_eq!(pool.tracked_keys(), keys.len());
    drop(handles);
    assert_eq!(pool.tracked_keys(), 0);
}
