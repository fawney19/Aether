//! Request writes and wallet settlements both need per-key exclusion. Retire an
//! entry when its last holder or waiter leaves, including on task cancellation.
//! No registry lock is held across an await or while executing database work.
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::sync::{Arc, Mutex as StdMutex};

use tokio::sync::{Mutex, MutexGuard};

const SHARDS: usize = 32;
type Shard = StdMutex<HashMap<Box<str>, Entry>>;

#[derive(Debug, Default)]
pub(crate) struct KeyedAsyncLockPool {
    hash: RandomState,
    shards: [Shard; SHARDS],
}

#[derive(Debug)]
struct Entry {
    mutex: Arc<Mutex<()>>,
    clients: usize,
}

/// Every caller registers before waiting. The guard borrows this handle, so it
/// cannot outlive registration. Changes to the count and removal are atomic
/// with respect to a new caller for the same key.
pub(crate) struct KeyedLock<'a> {
    shard: &'a Shard,
    key: &'a str,
    mutex: Arc<Mutex<()>>,
}

impl KeyedAsyncLockPool {
    pub(crate) fn lock_for<'a>(&'a self, key: &'a str) -> KeyedLock<'a> {
        let shard = &self.shards[self.hash.hash_one(key) as usize % SHARDS];
        let mut entries = shard.lock().unwrap_or_else(|error| error.into_inner());
        let mutex = if let Some(entry) = entries.get_mut(key) {
            entry.clients += 1;
            Arc::clone(&entry.mutex)
        } else {
            let mutex = Arc::new(Mutex::new(()));
            entries.insert(
                key.into(),
                Entry {
                    mutex: Arc::clone(&mutex),
                    clients: 1,
                },
            );
            mutex
        };
        KeyedLock { shard, key, mutex }
    }

    #[cfg(test)]
    fn tracked_keys(&self) -> usize {
        self.shards
            .iter()
            .map(|shard| shard.lock().unwrap().len())
            .sum()
    }
}

impl KeyedLock<'_> {
    pub(crate) async fn lock(&self) -> MutexGuard<'_, ()> {
        self.mutex.lock().await
    }
}

impl Drop for KeyedLock<'_> {
    fn drop(&mut self) {
        let mut entries = self.shard.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(entry) = entries.get_mut(self.key) {
            entry.clients -= 1;
            if entry.clients == 0 {
                entries.remove(self.key);
            }
        }
    }
}
#[cfg(test)]
mod tests;
