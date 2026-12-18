use std::collections::BTreeMap;
use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};

use aether_data_contracts::DataLayerError;
use aether_runtime_state::RuntimeQueueEntry;
use serde::Serialize;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const DEFAULT_ENCODING_BUDGET_BYTES: usize = 64 * 1024 * 1024;
const DEFAULT_ENCODING_JOBS: usize = 4;
const MAX_ENCODING_JOBS: usize = 128;

static ENCODING_BUDGET: LazyLock<Arc<DeadLetterEncodingBudget>> = LazyLock::new(|| {
    Arc::new(DeadLetterEncodingBudget::new(
        configured_limit(
            std::env::var("AETHER_USAGE_DLQ_ENCODING_BUDGET_BYTES")
                .ok()
                .as_deref(),
            DEFAULT_ENCODING_BUDGET_BYTES,
            maximum_budget_bytes(),
        ),
        configured_limit(
            std::env::var("AETHER_USAGE_DLQ_ENCODING_MAX_JOBS")
                .ok()
                .as_deref(),
            DEFAULT_ENCODING_JOBS,
            MAX_ENCODING_JOBS,
        ),
    ))
});

pub(crate) fn shared_dead_letter_encoding_budget() -> Arc<DeadLetterEncodingBudget> {
    Arc::clone(&ENCODING_BUDGET)
}

pub(crate) fn dead_letter_encoding_metrics() -> DeadLetterEncodingSnapshot {
    ENCODING_BUDGET.snapshot()
}

fn maximum_budget_bytes() -> usize {
    Semaphore::MAX_PERMITS.min(u32::MAX as usize)
}

fn configured_limit(raw: Option<&str>, fallback: usize, maximum: usize) -> usize {
    raw.and_then(|raw| raw.trim().parse::<u128>().ok())
        .filter(|value| *value > 0)
        .map(|value| value.min(maximum as u128) as usize)
        .unwrap_or(fallback.min(maximum))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DeadLetterEncodingSnapshot {
    pub(crate) limit_bytes: usize,
    pub(crate) job_limit: usize,
    pub(crate) reserved_bytes: usize,
    pub(crate) active_jobs: usize,
    pub(crate) capacity_rejected_total: u64,
    pub(crate) oversized_rejected_total: u64,
    pub(crate) encoded_total: u64,
}

/// Reserves raw string lengths plus their worst-case JSON encoding before any
/// clone or encoding allocation. This excludes collection/allocation overhead and
/// Redis command, packed-command, and connection buffers; it is not an RSS limit.
pub(crate) struct DeadLetterEncodingBudget {
    limit_bytes: usize,
    job_limit: usize,
    bytes: Arc<Semaphore>,
    jobs: Arc<Semaphore>,
    reserved_bytes: AtomicUsize,
    active_jobs: AtomicUsize,
    capacity_rejected_total: AtomicU64,
    oversized_rejected_total: AtomicU64,
    encoded_total: AtomicU64,
    #[cfg(test)]
    encode_hook: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl DeadLetterEncodingBudget {
    pub(crate) fn new(limit_bytes: usize, job_limit: usize) -> Self {
        let limit_bytes = limit_bytes.min(maximum_budget_bytes());
        let job_limit = job_limit.clamp(1, MAX_ENCODING_JOBS);
        Self {
            limit_bytes,
            job_limit,
            bytes: Arc::new(Semaphore::new(limit_bytes)),
            jobs: Arc::new(Semaphore::new(job_limit)),
            reserved_bytes: AtomicUsize::new(0),
            active_jobs: AtomicUsize::new(0),
            capacity_rejected_total: AtomicU64::new(0),
            oversized_rejected_total: AtomicU64::new(0),
            encoded_total: AtomicU64::new(0),
            #[cfg(test)]
            encode_hook: std::sync::Mutex::new(None),
        }
    }

    pub(crate) fn snapshot(&self) -> DeadLetterEncodingSnapshot {
        DeadLetterEncodingSnapshot {
            limit_bytes: self.limit_bytes,
            job_limit: self.job_limit,
            reserved_bytes: self.reserved_bytes.load(Ordering::Relaxed),
            active_jobs: self.active_jobs.load(Ordering::Relaxed),
            capacity_rejected_total: self.capacity_rejected_total.load(Ordering::Relaxed),
            oversized_rejected_total: self.oversized_rejected_total.load(Ordering::Relaxed),
            encoded_total: self.encoded_total.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn try_reserve(
        self: &Arc<Self>,
        entry: &RuntimeQueueEntry,
        error: &str,
    ) -> Result<DeadLetterEncodingReservation, DataLayerError> {
        let size = encoding_size(entry, error).filter(|size| size.total <= self.limit_bytes);
        let Some(size) = size else {
            self.oversized_rejected_total
                .fetch_add(1, Ordering::Relaxed);
            return Err(DataLayerError::InvalidInput(format!(
                "dead-letter raw fields and worst-case JSON exceed the {}-byte encoding budget",
                self.limit_bytes
            )));
        };
        let job_permit = Arc::clone(&self.jobs)
            .try_acquire_owned()
            .map_err(|_| self.capacity_error())?;
        let byte_permit = Arc::clone(&self.bytes)
            .try_acquire_many_owned(size.total as u32)
            .map_err(|_| self.capacity_error())?;
        self.reserved_bytes.fetch_add(size.total, Ordering::Relaxed);
        self.active_jobs.fetch_add(1, Ordering::Relaxed);
        Ok(DeadLetterEncodingReservation {
            budget: Arc::clone(self),
            size,
            _byte_permit: byte_permit,
            _job_permit: job_permit,
        })
    }

    fn capacity_error(&self) -> DataLayerError {
        self.capacity_rejected_total.fetch_add(1, Ordering::Relaxed);
        DataLayerError::TimedOut("dead-letter encoding capacity is exhausted".to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EncodingSize {
    json: usize,
    total: usize,
}

fn encoding_size(entry: &RuntimeQueueEntry, error: &str) -> Option<EncodingSize> {
    let mut raw = entry.id.len().checked_add(error.len())?;
    for (key, value) in &entry.fields {
        raw = raw.checked_add(key.len())?.checked_add(value.len())?;
    }
    checked_encoding_size(raw, entry.fields.len())
}

fn checked_encoding_size(raw: usize, field_count: usize) -> Option<EncodingSize> {
    // Every string byte needs at most six bytes (\u00XX). Each map entry adds
    // four quotes, a colon and at most one comma to the empty envelope.
    const EMPTY_ENVELOPE_BYTES: usize = br#"{"entry_id":"","fields":{},"error":""}"#.len();
    let json = raw
        .checked_mul(6)?
        .checked_add(field_count.checked_mul(6)?)?
        .checked_add(EMPTY_ENVELOPE_BYTES)?;
    Some(EncodingSize {
        json,
        total: raw.checked_add(json)?,
    })
}

pub(crate) struct DeadLetterEncodingReservation {
    budget: Arc<DeadLetterEncodingBudget>,
    size: EncodingSize,
    _byte_permit: OwnedSemaphorePermit,
    _job_permit: OwnedSemaphorePermit,
}

impl DeadLetterEncodingReservation {
    pub(crate) fn encode_owned(
        self,
        entry: RuntimeQueueEntry,
        error: String,
    ) -> impl std::future::Future<Output = Result<EncodedDeadLetter, DataLayerError>> + Send {
        let input = EncodingInput {
            entry,
            error,
            reservation: self,
        };
        async move {
            tokio::task::spawn_blocking(move || input.encode())
                .await
                .map_err(|error| {
                    DataLayerError::UnexpectedValue(format!(
                        "dead-letter encoding task failed: {error}"
                    ))
                })?
        }
    }
}

impl Drop for DeadLetterEncodingReservation {
    fn drop(&mut self) {
        self.budget
            .reserved_bytes
            .fetch_sub(self.size.total, Ordering::Relaxed);
        self.budget.active_jobs.fetch_sub(1, Ordering::Relaxed);
    }
}

// Field order also protects cancellation/panic: raw data is dropped before its
// reservation, including when a queued blocking task never starts.
struct EncodingInput {
    entry: RuntimeQueueEntry,
    error: String,
    reservation: DeadLetterEncodingReservation,
}

#[derive(Serialize)]
struct DeadLetterPayload<'a> {
    entry_id: &'a str,
    fields: &'a BTreeMap<String, String>,
    error: &'a str,
}

impl EncodingInput {
    fn encode(self) -> Result<EncodedDeadLetter, DataLayerError> {
        #[cfg(test)]
        {
            let hook = self.reservation.budget.encode_hook.lock().unwrap().take();
            if let Some(hook) = hook {
                hook();
            }
        }
        let mut writer = BoundedJsonWriter::new(self.reservation.size.json);
        serde_json::to_writer(
            &mut writer,
            &DeadLetterPayload {
                entry_id: &self.entry.id,
                fields: &self.entry.fields,
                error: &self.error,
            },
        )
        .map_err(|error| {
            DataLayerError::UnexpectedValue(format!(
                "failed to encode complete dead-letter fields: {error}"
            ))
        })?;
        let payload = String::from_utf8(writer.bytes).map_err(|error| {
            DataLayerError::UnexpectedValue(format!("dead-letter JSON was not UTF-8: {error}"))
        })?;
        self.reservation
            .budget
            .encoded_total
            .fetch_add(1, Ordering::Relaxed);
        Ok(EncodedDeadLetter {
            entry_id: self.entry.id,
            fields: BTreeMap::from([("payload".to_string(), payload)]),
            _reservation: self.reservation,
        })
    }
}

pub(crate) struct EncodedDeadLetter {
    pub(crate) entry_id: String,
    pub(crate) fields: BTreeMap<String, String>,
    // Remains owned by the result until transfer/append finishes.
    _reservation: DeadLetterEncodingReservation,
}

struct BoundedJsonWriter {
    bytes: Vec<u8>,
    max_bytes: usize,
}

impl BoundedJsonWriter {
    fn new(max_bytes: usize) -> Self {
        Self {
            bytes: Vec::new(),
            max_bytes,
        }
    }
}

impl Write for BoundedJsonWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.max_bytes.saturating_sub(self.bytes.len()) {
            return Err(io::Error::other("dead-letter JSON encoding bound exceeded"));
        }
        let required = self.bytes.len() + bytes.len();
        if required > self.bytes.capacity() {
            let capacity = required
                .max(self.bytes.capacity().saturating_mul(2))
                .min(self.max_bytes);
            self.bytes
                .try_reserve_exact(capacity - self.bytes.len())
                .map_err(|error| {
                    io::Error::other(format!("dead-letter JSON allocation failed: {error}"))
                })?;
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
#[cfg(test)]
mod tests;
