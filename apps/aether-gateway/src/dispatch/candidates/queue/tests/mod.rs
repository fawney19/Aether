use super::background::{
    parse_request_candidate_background_runtime_threads,
    spawn_on_request_candidate_background_runtime,
};
use super::compaction::compact_records_for_flush;
use super::flush::flush_batch;
use super::metrics::RequestCandidateQueueMetrics;
use super::retry::{
    request_candidate_retry_delay, request_candidate_retry_is_ready,
    request_candidate_write_error_disposition, RequestCandidateWriteErrorDisposition,
};
use super::worker::{
    collect_active_micro_batch, run_worker, MAX_CONSECUTIVE_ACTIVE_FLUSHES,
    MAX_CONSECUTIVE_PRIORITY_FLUSHES,
};
use super::{
    RequestCandidateActiveQueueMessage, RequestCandidateQueueConfig, RequestCandidateQueueLane,
    RequestCandidateQueueRuntime, RequestCandidateTerminalBarrier,
    RequestCandidateTerminalQueueRecord,
};
use aether_data_contracts::repository::candidates::{
    RequestCandidateReadRepository, RequestCandidateStatus, RequestCandidateWriteRepository,
    StoredRequestCandidate, UpsertRequestCandidateRecord,
};
use aether_data_runtime::repository::candidates::InMemoryRequestCandidateRepository;
use aether_data_runtime::DataLayerError;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Semaphore;

#[derive(Default)]
struct DelayedPendingRequestCandidateRepository {
    inner: InMemoryRequestCandidateRepository,
}

#[async_trait::async_trait]
impl RequestCandidateWriteRepository for DelayedPendingRequestCandidateRepository {
    async fn upsert(
        &self,
        candidate: UpsertRequestCandidateRecord,
    ) -> Result<StoredRequestCandidate, DataLayerError> {
        if candidate.status == RequestCandidateStatus::Pending {
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        self.inner.upsert(candidate).await
    }

    async fn delete_created_before(
        &self,
        created_before_unix_secs: u64,
        limit: usize,
    ) -> Result<usize, DataLayerError> {
        self.inner
            .delete_created_before(created_before_unix_secs, limit)
            .await
    }
}

#[derive(Default)]
struct CountingBatchRequestCandidateRepository {
    inner: InMemoryRequestCandidateRepository,
    upsert_calls: AtomicUsize,
    upsert_many_calls: AtomicUsize,
    active_upsert_many: AtomicUsize,
    max_active_upsert_many: AtomicUsize,
}

struct BlockingFirstBatchRequestCandidateRepository {
    inner: InMemoryRequestCandidateRepository,
    batches: Mutex<Vec<Vec<UpsertRequestCandidateRecord>>>,
    block_first: AtomicBool,
    first_batch_started: tokio::sync::Notify,
    release_first_batch: tokio::sync::Notify,
}

struct BlockingStreamingBatchRequestCandidateRepository {
    inner: InMemoryRequestCandidateRepository,
    block_streaming: AtomicBool,
    streaming_batch_started: tokio::sync::Notify,
    release_streaming_batch: tokio::sync::Notify,
}

struct FailUntilReleasedRequestCandidateRepository {
    inner: InMemoryRequestCandidateRepository,
    failing: AtomicBool,
    attempts: AtomicUsize,
    first_attempt: tokio::sync::Notify,
}

#[derive(Default)]
struct PoisonPendingRequestCandidateRepository {
    inner: InMemoryRequestCandidateRepository,
    attempts: AtomicUsize,
    poison_attempts: AtomicUsize,
}

#[derive(Default)]
struct GlobalFailureRequestCandidateRepository {
    attempts: AtomicUsize,
}

#[derive(Default)]
struct RetryThenGlobalFailureRequestCandidateRepository {
    attempts: AtomicUsize,
}

#[async_trait::async_trait]
impl RequestCandidateWriteRepository for PoisonPendingRequestCandidateRepository {
    async fn upsert(
        &self,
        candidate: UpsertRequestCandidateRecord,
    ) -> Result<StoredRequestCandidate, DataLayerError> {
        self.inner.upsert(candidate).await
    }

    async fn upsert_many(
        &self,
        candidates: Vec<UpsertRequestCandidateRecord>,
    ) -> Result<usize, DataLayerError> {
        self.attempts.fetch_add(1, Ordering::AcqRel);
        if candidates.iter().any(|candidate| {
            candidate.request_id == "poison" && candidate.status == RequestCandidateStatus::Pending
        }) {
            self.poison_attempts.fetch_add(1, Ordering::AcqRel);
            return Err(DataLayerError::Postgres(
                "error returned from database: unsupported Unicode escape sequence (SQLSTATE 22P05)"
                    .to_string(),
            ));
        }
        let count = candidates.len();
        for candidate in candidates {
            self.inner.upsert(candidate).await?;
        }
        Ok(count)
    }

    async fn delete_created_before(
        &self,
        created_before_unix_secs: u64,
        limit: usize,
    ) -> Result<usize, DataLayerError> {
        self.inner
            .delete_created_before(created_before_unix_secs, limit)
            .await
    }
}

#[async_trait::async_trait]
impl RequestCandidateWriteRepository for GlobalFailureRequestCandidateRepository {
    async fn upsert(
        &self,
        _candidate: UpsertRequestCandidateRecord,
    ) -> Result<StoredRequestCandidate, DataLayerError> {
        unreachable!("queue tests use batched candidate persistence")
    }

    async fn upsert_many(
        &self,
        _candidates: Vec<UpsertRequestCandidateRecord>,
    ) -> Result<usize, DataLayerError> {
        self.attempts.fetch_add(1, Ordering::AcqRel);
        Err(DataLayerError::Postgres(
            "relation does not exist (SQLSTATE 42P01)".to_string(),
        ))
    }

    async fn delete_created_before(
        &self,
        _created_before_unix_secs: u64,
        _limit: usize,
    ) -> Result<usize, DataLayerError> {
        Ok(0)
    }
}

#[async_trait::async_trait]
impl RequestCandidateWriteRepository for RetryThenGlobalFailureRequestCandidateRepository {
    async fn upsert(
        &self,
        _candidate: UpsertRequestCandidateRecord,
    ) -> Result<StoredRequestCandidate, DataLayerError> {
        unreachable!("queue tests use batched candidate persistence")
    }

    async fn upsert_many(
        &self,
        _candidates: Vec<UpsertRequestCandidateRecord>,
    ) -> Result<usize, DataLayerError> {
        match self.attempts.fetch_add(1, Ordering::AcqRel) {
            0 => Err(DataLayerError::TimedOut(
                "injected retryable database failure".to_string(),
            )),
            _ => Err(DataLayerError::Postgres(
                "relation does not exist (SQLSTATE 42P01)".to_string(),
            )),
        }
    }

    async fn delete_created_before(
        &self,
        _created_before_unix_secs: u64,
        _limit: usize,
    ) -> Result<usize, DataLayerError> {
        Ok(0)
    }
}

impl Default for FailUntilReleasedRequestCandidateRepository {
    fn default() -> Self {
        Self {
            inner: InMemoryRequestCandidateRepository::default(),
            failing: AtomicBool::new(true),
            attempts: AtomicUsize::new(0),
            first_attempt: tokio::sync::Notify::new(),
        }
    }
}

#[async_trait::async_trait]
impl RequestCandidateWriteRepository for FailUntilReleasedRequestCandidateRepository {
    async fn upsert(
        &self,
        candidate: UpsertRequestCandidateRecord,
    ) -> Result<StoredRequestCandidate, DataLayerError> {
        self.inner.upsert(candidate).await
    }

    async fn upsert_many(
        &self,
        candidates: Vec<UpsertRequestCandidateRecord>,
    ) -> Result<usize, DataLayerError> {
        if self.attempts.fetch_add(1, Ordering::AcqRel) == 0 {
            self.first_attempt.notify_one();
        }
        if self.failing.load(Ordering::Acquire) {
            return Err(DataLayerError::TimedOut(
                "injected sustained request candidate failure".to_string(),
            ));
        }
        let count = candidates.len();
        for candidate in candidates {
            self.inner.upsert(candidate).await?;
        }
        Ok(count)
    }

    async fn delete_created_before(
        &self,
        created_before_unix_secs: u64,
        limit: usize,
    ) -> Result<usize, DataLayerError> {
        self.inner
            .delete_created_before(created_before_unix_secs, limit)
            .await
    }
}

#[derive(Default)]
struct FailThenBlockPendingRetryRequestCandidateRepository {
    inner: InMemoryRequestCandidateRepository,
    batches: Mutex<Vec<Vec<UpsertRequestCandidateRecord>>>,
    pending_attempts: AtomicUsize,
    retry_started: tokio::sync::Notify,
    release_retry: tokio::sync::Notify,
}

impl Default for BlockingStreamingBatchRequestCandidateRepository {
    fn default() -> Self {
        Self {
            inner: InMemoryRequestCandidateRepository::default(),
            block_streaming: AtomicBool::new(true),
            streaming_batch_started: tokio::sync::Notify::new(),
            release_streaming_batch: tokio::sync::Notify::new(),
        }
    }
}

#[async_trait::async_trait]
impl RequestCandidateWriteRepository for BlockingStreamingBatchRequestCandidateRepository {
    async fn upsert(
        &self,
        candidate: UpsertRequestCandidateRecord,
    ) -> Result<StoredRequestCandidate, DataLayerError> {
        self.inner.upsert(candidate).await
    }

    async fn upsert_many(
        &self,
        candidates: Vec<UpsertRequestCandidateRecord>,
    ) -> Result<usize, DataLayerError> {
        if candidates
            .first()
            .is_some_and(|candidate| candidate.status == RequestCandidateStatus::Streaming)
            && self.block_streaming.swap(false, Ordering::AcqRel)
        {
            self.streaming_batch_started.notify_one();
            self.release_streaming_batch.notified().await;
        }
        let count = candidates.len();
        for candidate in candidates {
            self.inner.upsert(candidate).await?;
        }
        Ok(count)
    }

    async fn delete_created_before(
        &self,
        created_before_unix_secs: u64,
        limit: usize,
    ) -> Result<usize, DataLayerError> {
        self.inner
            .delete_created_before(created_before_unix_secs, limit)
            .await
    }
}

#[async_trait::async_trait]
impl RequestCandidateWriteRepository for FailThenBlockPendingRetryRequestCandidateRepository {
    async fn upsert(
        &self,
        candidate: UpsertRequestCandidateRecord,
    ) -> Result<StoredRequestCandidate, DataLayerError> {
        self.inner.upsert(candidate).await
    }

    async fn upsert_many(
        &self,
        candidates: Vec<UpsertRequestCandidateRecord>,
    ) -> Result<usize, DataLayerError> {
        self.batches
            .lock()
            .expect("pending retry batch recorder lock")
            .push(candidates.clone());
        if candidates
            .first()
            .is_some_and(|candidate| candidate.status == RequestCandidateStatus::Pending)
        {
            match self.pending_attempts.fetch_add(1, Ordering::AcqRel) {
                0 => {
                    return Err(DataLayerError::TimedOut(
                        "injected pending batch failure".to_string(),
                    ));
                }
                1 => {
                    self.retry_started.notify_one();
                    self.release_retry.notified().await;
                }
                _ => {}
            }
        }
        let count = candidates.len();
        for candidate in candidates {
            self.inner.upsert(candidate).await?;
        }
        Ok(count)
    }

    async fn delete_created_before(
        &self,
        created_before_unix_secs: u64,
        limit: usize,
    ) -> Result<usize, DataLayerError> {
        self.inner
            .delete_created_before(created_before_unix_secs, limit)
            .await
    }
}

#[derive(Default)]
struct RecordingBatchRequestCandidateRepository {
    inner: InMemoryRequestCandidateRepository,
    batches: Mutex<Vec<Vec<UpsertRequestCandidateRecord>>>,
    fail_next_batch: AtomicBool,
}

impl RecordingBatchRequestCandidateRepository {
    fn fail_next_batch(&self) {
        self.fail_next_batch.store(true, Ordering::Release);
    }

    fn batches(&self) -> Vec<Vec<UpsertRequestCandidateRecord>> {
        self.batches.lock().expect("batch recorder lock").clone()
    }
}

#[async_trait::async_trait]
impl RequestCandidateWriteRepository for RecordingBatchRequestCandidateRepository {
    async fn upsert(
        &self,
        candidate: UpsertRequestCandidateRecord,
    ) -> Result<StoredRequestCandidate, DataLayerError> {
        self.inner.upsert(candidate).await
    }

    async fn upsert_many(
        &self,
        candidates: Vec<UpsertRequestCandidateRecord>,
    ) -> Result<usize, DataLayerError> {
        assert!(super::compaction::request_candidate_slots_are_unique(
            &candidates
        ));
        self.batches
            .lock()
            .expect("batch recorder lock")
            .push(candidates.clone());
        if self.fail_next_batch.swap(false, Ordering::AcqRel) {
            return Err(DataLayerError::TimedOut(
                "injected request candidate batch failure".to_string(),
            ));
        }
        let count = candidates.len();
        for candidate in candidates {
            self.inner.upsert(candidate).await?;
        }
        Ok(count)
    }

    async fn delete_created_before(
        &self,
        created_before_unix_secs: u64,
        limit: usize,
    ) -> Result<usize, DataLayerError> {
        self.inner
            .delete_created_before(created_before_unix_secs, limit)
            .await
    }
}

impl Default for BlockingFirstBatchRequestCandidateRepository {
    fn default() -> Self {
        Self {
            inner: InMemoryRequestCandidateRepository::default(),
            batches: Mutex::new(Vec::new()),
            block_first: AtomicBool::new(true),
            first_batch_started: tokio::sync::Notify::new(),
            release_first_batch: tokio::sync::Notify::new(),
        }
    }
}

#[async_trait::async_trait]
impl RequestCandidateWriteRepository for BlockingFirstBatchRequestCandidateRepository {
    async fn upsert(
        &self,
        candidate: UpsertRequestCandidateRecord,
    ) -> Result<StoredRequestCandidate, DataLayerError> {
        self.inner.upsert(candidate).await
    }

    async fn upsert_many(
        &self,
        candidates: Vec<UpsertRequestCandidateRecord>,
    ) -> Result<usize, DataLayerError> {
        self.batches
            .lock()
            .expect("batch recorder lock")
            .push(candidates.clone());
        if self.block_first.swap(false, Ordering::AcqRel) {
            self.first_batch_started.notify_one();
            self.release_first_batch.notified().await;
        }
        let count = candidates.len();
        for candidate in candidates {
            self.inner.upsert(candidate).await?;
        }
        Ok(count)
    }

    async fn delete_created_before(
        &self,
        created_before_unix_secs: u64,
        limit: usize,
    ) -> Result<usize, DataLayerError> {
        self.inner
            .delete_created_before(created_before_unix_secs, limit)
            .await
    }
}

#[async_trait::async_trait]
impl RequestCandidateWriteRepository for CountingBatchRequestCandidateRepository {
    async fn upsert(
        &self,
        candidate: UpsertRequestCandidateRecord,
    ) -> Result<StoredRequestCandidate, DataLayerError> {
        self.upsert_calls.fetch_add(1, Ordering::AcqRel);
        self.inner.upsert(candidate).await
    }

    async fn upsert_many(
        &self,
        candidates: Vec<UpsertRequestCandidateRecord>,
    ) -> Result<usize, DataLayerError> {
        self.upsert_many_calls.fetch_add(1, Ordering::AcqRel);
        let active = self.active_upsert_many.fetch_add(1, Ordering::AcqRel) + 1;
        self.max_active_upsert_many
            .fetch_max(active, Ordering::AcqRel);
        tokio::time::sleep(Duration::from_millis(30)).await;
        let count = candidates.len();
        for candidate in candidates {
            self.inner.upsert(candidate).await?;
        }
        self.active_upsert_many.fetch_sub(1, Ordering::AcqRel);
        Ok(count)
    }

    async fn delete_created_before(
        &self,
        created_before_unix_secs: u64,
        limit: usize,
    ) -> Result<usize, DataLayerError> {
        self.inner
            .delete_created_before(created_before_unix_secs, limit)
            .await
    }
}

fn record(
    request_id: &str,
    candidate_index: u32,
    retry_index: u32,
    status: RequestCandidateStatus,
) -> UpsertRequestCandidateRecord {
    UpsertRequestCandidateRecord {
        id: format!("{request_id}-{candidate_index}-{retry_index}-{status:?}"),
        request_id: request_id.to_string(),
        user_id: None,
        api_key_id: None,
        username: None,
        api_key_name: None,
        candidate_index,
        retry_index,
        provider_id: None,
        endpoint_id: None,
        key_id: None,
        status,
        skip_reason: None,
        is_cached: None,
        status_code: None,
        error_type: None,
        error_message: None,
        latency_ms: None,
        concurrent_requests: None,
        extra_data: None,
        required_capabilities: None,
        created_at_unix_ms: None,
        started_at_unix_ms: None,
        finished_at_unix_ms: None,
    }
}

struct EnvGuard {
    key: &'static str,
    previous: Option<String>,
}

impl EnvGuard {
    fn unset(key: &'static str) -> Self {
        let previous = std::env::var(key).ok();
        std::env::remove_var(key);
        Self { key, previous }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.as_ref() {
            std::env::set_var(self.key, previous);
        } else {
            std::env::remove_var(self.key);
        }
    }
}
mod backpressure;
mod batching;
mod compaction;
mod lanes;
mod ordering;
mod retry;
