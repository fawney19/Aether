//! Track per-request lifecycle generations, cancellation and first-byte markers.

use super::retry::retry_worker_index;
use super::submission::LIFECYCLE_SUBMISSION_MAX_BUFFER;
use crate::request_metadata::retain_first_byte_request_metadata;
use crate::{UsageEvent, UsageRuntimeConfig};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex, Weak};
use std::time::{Duration, Instant};

const LIFECYCLE_COALESCER_CLOSE_TTL: Duration = Duration::from_secs(30);
const LIFECYCLE_COALESCER_COMPACT_INTERVAL: Duration = Duration::from_secs(1);

const LIFECYCLE_COALESCER_SHARD_COUNT: usize = 64;

#[derive(Debug)]
pub(super) struct LifecycleEventCoalescerShard {
    pub(super) entries: tokio::sync::Mutex<HashMap<String, LifecycleEventCoalescerEntry>>,
    pub(super) next_compaction_at: StdMutex<Option<Instant>>,
}

impl Default for LifecycleEventCoalescerShard {
    fn default() -> Self {
        Self {
            entries: tokio::sync::Mutex::new(HashMap::new()),
            next_compaction_at: StdMutex::new(None),
        }
    }
}

#[derive(Debug)]
pub(super) struct LifecycleEventCoalescer {
    pub(super) shards: Vec<LifecycleEventCoalescerShard>,
    pub(super) admission: Arc<tokio::sync::Semaphore>,
    generation_counter: AtomicU64,
    pub(super) entry_count: AtomicUsize,
    pub(super) rejected_total: AtomicU64,
    pub(super) compact_total: AtomicU64,
    pub(super) compact_entries_scanned_total: AtomicU64,
}

impl Default for LifecycleEventCoalescer {
    fn default() -> Self {
        Self::new(UsageRuntimeConfig::default().enqueue_retry_buffer_capacity)
    }
}

impl LifecycleEventCoalescer {
    pub(super) fn new(capacity: usize) -> Self {
        let capacity = capacity.clamp(1, LIFECYCLE_SUBMISSION_MAX_BUFFER);
        Self {
            shards: (0..LIFECYCLE_COALESCER_SHARD_COUNT)
                .map(|_| LifecycleEventCoalescerShard::default())
                .collect(),
            admission: Arc::new(tokio::sync::Semaphore::new(capacity)),
            generation_counter: AtomicU64::new(0),
            entry_count: AtomicUsize::new(0),
            rejected_total: AtomicU64::new(0),
            compact_total: AtomicU64::new(0),
            compact_entries_scanned_total: AtomicU64::new(0),
        }
    }
}

#[derive(Debug)]
pub(super) struct LifecycleEventCoalescerEntry {
    pub(super) generation: u64,
    pub(super) terminal_seen_at: Option<Instant>,
    terminal_cancels_first_byte: bool,
    pub(super) first_byte_seen_at: Option<Instant>,
    first_byte_persistence_pending: bool,
    _admission: tokio::sync::OwnedSemaphorePermit,
}

impl LifecycleEventCoalescer {
    fn try_new_entry(&self) -> Option<LifecycleEventCoalescerEntry> {
        let admission = Arc::clone(&self.admission).try_acquire_owned().ok()?;
        Some(LifecycleEventCoalescerEntry {
            generation: 0,
            terminal_seen_at: None,
            terminal_cancels_first_byte: false,
            first_byte_seen_at: None,
            first_byte_persistence_pending: false,
            _admission: admission,
        })
    }

    pub(super) fn record_rejected(&self) {
        self.rejected_total.fetch_add(1, Ordering::AcqRel);
    }

    pub(super) async fn register(&self, request_id: String) -> Option<u64> {
        loop {
            let now = Instant::now();
            let shard_index = self.shard_index(&request_id);
            let shard = &self.shards[shard_index];
            let mut entries = shard.entries.lock().await;
            self.compact_if_due(shard_index, &mut entries, now);
            let before = entries.len();
            if !entries.contains_key(&request_id) {
                let Some(entry) = self.try_new_entry() else {
                    drop(entries);
                    if self.evict_completed_first_byte_entry(&request_id).await {
                        continue;
                    }
                    self.record_rejected();
                    return None;
                };
                entries.insert(request_id.clone(), entry);
            }
            let entry = entries
                .get_mut(&request_id)
                .expect("coalescer entry should exist after admission");
            if lifecycle_event_is_closed(entry, now) {
                self.adjust_entry_count(before, entries.len());
                return None;
            }
            entry.generation = self.next_generation();
            entry.terminal_seen_at = None;
            entry.terminal_cancels_first_byte = false;
            entry.first_byte_seen_at = None;
            entry.first_byte_persistence_pending = false;
            let generation = entry.generation;
            self.adjust_entry_count(before, entries.len());
            return Some(generation);
        }
    }

    #[cfg(test)]
    pub(super) async fn cancel(&self, request_id: &str) {
        loop {
            if !self.ensure_terminal_entry(request_id).await {
                return;
            }
            let now = Instant::now();
            let shard = &self.shards[self.shard_index(request_id)];
            let mut entries = shard.entries.lock().await;
            let Some(entry) = entries.get_mut(request_id) else {
                continue;
            };
            entry.generation = self.next_generation();
            entry.terminal_seen_at = Some(now);
            entry.terminal_cancels_first_byte = true;
            entry.first_byte_persistence_pending = false;
            return;
        }
    }

    pub(super) async fn cancel_delayed_for_queued_terminal(&self, request_id: &str) {
        loop {
            if !self.ensure_terminal_entry(request_id).await {
                return;
            }
            let now = Instant::now();
            let shard = &self.shards[self.shard_index(request_id)];
            let mut entries = shard.entries.lock().await;
            let Some(entry) = entries.get_mut(request_id) else {
                continue;
            };
            if hard_terminal_cancel_is_active(entry, now) {
                return;
            }
            if !entry.first_byte_persistence_pending {
                entry.generation = self.next_generation();
            }
            entry.terminal_seen_at = Some(now);
            entry.terminal_cancels_first_byte = false;
            return;
        }
    }

    pub(super) async fn mark_first_byte(&self, request_id: &str) -> Option<u64> {
        loop {
            let now = Instant::now();
            let shard_index = self.shard_index(request_id);
            let shard = &self.shards[shard_index];
            let mut entries = shard.entries.lock().await;
            self.compact_if_due(shard_index, &mut entries, now);
            let before = entries.len();
            if !entries.contains_key(request_id) {
                let Some(entry) = self.try_new_entry() else {
                    drop(entries);
                    if self.evict_completed_first_byte_entry(request_id).await {
                        continue;
                    }
                    self.record_rejected();
                    return None;
                };
                entries.insert(request_id.to_string(), entry);
            }
            let entry = entries
                .get_mut(request_id)
                .expect("coalescer first-byte entry should exist after admission");
            if hard_terminal_cancel_is_active(entry, now) || first_byte_marker_is_active(entry, now)
            {
                self.adjust_entry_count(before, entries.len());
                return None;
            }
            entry.generation = self.next_generation();
            entry.first_byte_seen_at = Some(now);
            entry.first_byte_persistence_pending = true;
            let generation = entry.generation;
            self.adjust_entry_count(before, entries.len());
            return Some(generation);
        }
    }

    pub(super) async fn complete_first_byte(&self, request_id: &str, generation: u64) {
        let shard = &self.shards[self.shard_index(request_id)];
        let mut entries = shard.entries.lock().await;
        if let Some(entry) = entries.get_mut(request_id).filter(|entry| {
            entry.generation == generation
                && entry.first_byte_persistence_pending
                && !entry.terminal_cancels_first_byte
        }) {
            entry.first_byte_seen_at = Some(Instant::now());
            entry.first_byte_persistence_pending = false;
        }
    }

    pub(super) async fn rollback_first_byte(&self, request_id: &str, generation: u64) {
        let now = Instant::now();
        let shard = &self.shards[self.shard_index(request_id)];
        let mut entries = shard.entries.lock().await;
        let before = entries.len();
        if let Some(entry) = entries
            .get_mut(request_id)
            .filter(|entry| entry.generation == generation && entry.first_byte_persistence_pending)
        {
            if terminal_cancel_is_active(entry, now) {
                entry.generation = self.next_generation();
                entry.first_byte_seen_at = None;
                entry.first_byte_persistence_pending = false;
            } else {
                entries.remove(request_id);
            }
        }
        self.adjust_entry_count(before, entries.len());
    }

    pub(super) async fn first_byte_is_current(&self, request_id: &str, generation: u64) -> bool {
        let now = Instant::now();
        self.shards[self.shard_index(request_id)]
            .entries
            .lock()
            .await
            .get(request_id)
            .is_some_and(|entry| {
                entry.generation == generation
                    && entry.first_byte_persistence_pending
                    && !hard_terminal_cancel_is_active(entry, now)
            })
    }

    pub(super) async fn abandon(&self, request_id: &str, generation: u64) {
        let shard = &self.shards[self.shard_index(request_id)];
        let mut entries = shard.entries.lock().await;
        let before = entries.len();
        if entries
            .get(request_id)
            .is_some_and(|entry| entry.generation == generation)
        {
            entries.remove(request_id);
        }
        self.adjust_entry_count(before, entries.len());
    }

    pub(super) async fn should_emit(&self, request_id: &str, generation: u64) -> bool {
        let now = Instant::now();
        let shard_index = self.shard_index(request_id);
        let shard = &self.shards[shard_index];
        let mut entries = shard.entries.lock().await;
        let before = entries.len();
        let Some(entry) = entries.get(request_id) else {
            return false;
        };
        let closed = lifecycle_event_is_closed(entry, now);
        let should_emit = entry.generation == generation && !closed;
        if should_emit {
            entries.remove(request_id);
        }
        self.adjust_entry_count(before, entries.len());
        self.compact_if_due(shard_index, &mut entries, now);
        should_emit
    }

    async fn ensure_terminal_entry(&self, request_id: &str) -> bool {
        loop {
            let shard_index = self.shard_index(request_id);
            let shard = &self.shards[shard_index];
            let mut entries = shard.entries.lock().await;
            self.compact_if_due(shard_index, &mut entries, Instant::now());
            if entries.contains_key(request_id) {
                return true;
            }
            if let Some(entry) = self.try_new_entry() {
                let before = entries.len();
                entries.insert(request_id.to_string(), entry);
                self.adjust_entry_count(before, entries.len());
                return true;
            }
            drop(entries);

            if !self.evict_for_terminal_entry(request_id).await {
                self.record_rejected();
                return false;
            }
        }
    }

    async fn evict_for_terminal_entry(&self, excluded_request_id: &str) -> bool {
        let now = Instant::now();
        let start = self.shard_index(excluded_request_id);
        for offset in 0..self.shards.len() {
            let shard = &self.shards[(start + offset) % self.shards.len()];
            let mut entries = shard.entries.lock().await;
            let candidate = entries
                .iter()
                .find(|(request_id, entry)| {
                    // A terminal supersedes a delayed intermediate, but never another active
                    // terminal marker or an in-flight first-byte persistence operation.
                    request_id.as_str() != excluded_request_id
                        && !entry.first_byte_persistence_pending
                        && !terminal_cancel_is_active(entry, now)
                })
                .map(|(request_id, _)| request_id.clone());
            if let Some(request_id) = candidate {
                let before = entries.len();
                entries.remove(&request_id);
                self.adjust_entry_count(before, entries.len());
                return true;
            }
        }
        false
    }

    async fn evict_completed_first_byte_entry(&self, excluded_request_id: &str) -> bool {
        let now = Instant::now();
        let start = self.shard_index(excluded_request_id);
        for offset in 0..self.shards.len() {
            let shard = &self.shards[(start + offset) % self.shards.len()];
            let mut entries = shard.entries.lock().await;
            let candidate = entries
                .iter()
                .find(|(request_id, entry)| {
                    request_id.as_str() != excluded_request_id
                        && !entry.first_byte_persistence_pending
                        && entry.first_byte_seen_at.is_some()
                        && !terminal_cancel_is_active(entry, now)
                })
                .map(|(request_id, _)| request_id.clone());
            if let Some(request_id) = candidate {
                let before = entries.len();
                entries.remove(&request_id);
                self.adjust_entry_count(before, entries.len());
                return true;
            }
        }
        false
    }

    fn next_generation(&self) -> u64 {
        self.generation_counter
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1)
    }

    pub(super) fn shard_index(&self, request_id: &str) -> usize {
        retry_worker_index(request_id, self.shards.len())
    }

    fn adjust_entry_count(&self, before: usize, after: usize) {
        match after.cmp(&before) {
            std::cmp::Ordering::Greater => {
                self.entry_count
                    .fetch_add(after.saturating_sub(before), Ordering::AcqRel);
            }
            std::cmp::Ordering::Less => {
                self.entry_count
                    .fetch_sub(before.saturating_sub(after), Ordering::AcqRel);
            }
            std::cmp::Ordering::Equal => {}
        }
    }

    pub(super) fn compact_if_due(
        &self,
        shard_index: usize,
        entries: &mut HashMap<String, LifecycleEventCoalescerEntry>,
        now: Instant,
    ) {
        let shard = &self.shards[shard_index];
        let Ok(mut next_compaction_at) = shard.next_compaction_at.lock() else {
            return;
        };
        if next_compaction_at.is_some_and(|deadline| now < deadline) {
            return;
        }
        *next_compaction_at = Some(now + LIFECYCLE_COALESCER_COMPACT_INTERVAL);
        if entries.is_empty() {
            return;
        }
        let before = entries.len();
        self.compact_total.fetch_add(1, Ordering::AcqRel);
        self.compact_entries_scanned_total.fetch_add(
            u64::try_from(entries.len()).unwrap_or(u64::MAX),
            Ordering::AcqRel,
        );
        Self::compact_locked(entries, now);
        self.adjust_entry_count(before, entries.len());
    }

    fn compact_locked(entries: &mut HashMap<String, LifecycleEventCoalescerEntry>, now: Instant) {
        entries.retain(|_, entry| {
            let has_close_marker =
                entry.terminal_seen_at.is_some() || entry.first_byte_seen_at.is_some();
            !has_close_marker || lifecycle_event_is_closed(entry, now)
        });
    }
}

pub(super) async fn run_lifecycle_coalescer_compactor(coalescer: Weak<LifecycleEventCoalescer>) {
    let mut interval = tokio::time::interval(LIFECYCLE_COALESCER_COMPACT_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    interval.tick().await;
    loop {
        interval.tick().await;
        let Some(coalescer) = coalescer.upgrade() else {
            break;
        };
        let now = Instant::now();
        for shard_index in 0..coalescer.shards.len() {
            let shard = &coalescer.shards[shard_index];
            let mut entries = shard.entries.lock().await;
            coalescer.compact_if_due(shard_index, &mut entries, now);
        }
    }
}

fn terminal_cancel_is_active(entry: &LifecycleEventCoalescerEntry, now: Instant) -> bool {
    entry
        .terminal_seen_at
        .is_some_and(|seen_at| now.duration_since(seen_at) <= LIFECYCLE_COALESCER_CLOSE_TTL)
}

fn hard_terminal_cancel_is_active(entry: &LifecycleEventCoalescerEntry, now: Instant) -> bool {
    entry.terminal_cancels_first_byte && terminal_cancel_is_active(entry, now)
}

fn first_byte_marker_is_active(entry: &LifecycleEventCoalescerEntry, now: Instant) -> bool {
    entry.first_byte_persistence_pending
        || entry
            .first_byte_seen_at
            .is_some_and(|seen_at| now.duration_since(seen_at) <= LIFECYCLE_COALESCER_CLOSE_TTL)
}

fn lifecycle_event_is_closed(entry: &LifecycleEventCoalescerEntry, now: Instant) -> bool {
    terminal_cancel_is_active(entry, now) || first_byte_marker_is_active(entry, now)
}

pub(super) fn make_first_byte_event_lightweight(mut event: UsageEvent) -> UsageEvent {
    let data = &mut event.data;
    data.request_headers = None;
    data.request_body = None;
    data.provider_request_headers = None;
    data.provider_request_body = None;
    data.response_headers = None;
    data.response_body = None;
    data.client_response_headers = None;
    data.client_response_body = None;
    data.request_metadata = retain_first_byte_request_metadata(data.request_metadata.take());
    event
}
