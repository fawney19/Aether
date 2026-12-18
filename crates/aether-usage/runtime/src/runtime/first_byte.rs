//! Persist first-byte markers in bounded batches and clean up reservations.

use super::coalescer::LifecycleEventCoalescer;
use super::ordered::OrderedLifecycleCompletion;
use super::{
    catch_usage_writer_panic, should_log_usage_retry_counter, UsageRuntime, UsageRuntimeAccess,
};
use crate::executor::spawn_on_usage_background_runtime;
use crate::shutdown::UsageBackgroundTasks;
use crate::{
    build_upsert_usage_record_from_event, UsageEvent, UsageRecordWriter, UsageRuntimeConfig,
};
use aether_data_contracts::repository::usage::UpsertUsageRecord;
use aether_data_contracts::DataLayerError;
use async_trait::async_trait;
use futures_util::StreamExt;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tracing::warn;

const FIRST_BYTE_PERSISTENCE_DEFAULT_CONCURRENCY: usize = 32;
const FIRST_BYTE_PERSISTENCE_MAX_BUFFER: usize = 32_768;
// Keep the first-byte path off the request task while amortizing the single
// transaction used by the PostgreSQL batch writer. The adapter still chunks
// the statement at 128 rows, so this increases rows per commit without
// exceeding PostgreSQL's bind/statement limits.
const FIRST_BYTE_PERSISTENCE_BATCH_SIZE: usize = 512;
const FIRST_BYTE_PERSISTENCE_BATCH_FLUSH_INTERVAL: Duration = Duration::from_millis(1);
const FIRST_BYTE_PERSISTENCE_MAX_BATCH_CONCURRENCY: usize = 4;

#[derive(Debug, Default)]
pub(super) struct FirstBytePersistenceState {
    pub(super) capacity: usize,
    pub(super) pending: AtomicUsize,
    pub(super) max_pending: AtomicUsize,
    pub(super) dispatched_total: AtomicU64,
    pub(super) overflow_total: AtomicU64,
    pub(super) cancelled_total: AtomicU64,
    pub(super) direct_succeeded_total: AtomicU64,
    pub(super) direct_failed_total: AtomicU64,
    pub(super) batch_flush_total: AtomicU64,
    pub(super) batch_records_total: AtomicU64,
    pub(super) max_batch_size: AtomicUsize,
    pub(super) batch_failed_total: AtomicU64,
    pub(super) fallback_accepted_total: AtomicU64,
    pub(super) fallback_failed_total: AtomicU64,
}

impl FirstBytePersistenceState {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            capacity,
            ..Self::default()
        }
    }

    pub(super) fn record_dispatched(&self) {
        self.dispatched_total.fetch_add(1, Ordering::AcqRel);
        let pending = self.pending.fetch_add(1, Ordering::AcqRel) + 1;
        self.max_pending.fetch_max(pending, Ordering::AcqRel);
    }

    pub(super) fn record_finished(&self) {
        self.pending.fetch_sub(1, Ordering::AcqRel);
    }
}

struct FirstBytePersistencePendingGuard {
    state: Arc<FirstBytePersistenceState>,
}

impl Drop for FirstBytePersistencePendingGuard {
    fn drop(&mut self) {
        self.state.record_finished();
    }
}

struct FirstByteMarkerCleanup {
    coalescer: Arc<LifecycleEventCoalescer>,
    request_id: String,
    generation: u64,
}

impl FirstByteMarkerCleanup {
    async fn rollback(self) {
        self.coalescer
            .rollback_first_byte(&self.request_id, self.generation)
            .await;
    }
}

pub(super) struct FirstByteMarkerGuard {
    cleanup: Option<FirstByteMarkerCleanup>,
}

impl FirstByteMarkerGuard {
    pub(super) fn new(
        coalescer: Arc<LifecycleEventCoalescer>,
        request_id: String,
        generation: u64,
    ) -> Self {
        Self {
            cleanup: Some(FirstByteMarkerCleanup {
                coalescer,
                request_id,
                generation,
            }),
        }
    }

    pub(super) fn disarm(&mut self) {
        self.cleanup.take();
    }
}

impl Drop for FirstByteMarkerGuard {
    fn drop(&mut self) {
        let Some(cleanup) = self.cleanup.take() else {
            return;
        };
        spawn_on_usage_background_runtime(async move {
            cleanup.rollback().await;
        });
    }
}

#[async_trait]
pub(super) trait FirstBytePersistenceItem: Send + Sync {
    fn batch_identity(&self) -> Option<usize>;
    async fn is_current(&self) -> bool;
    fn build_record(&self) -> Result<UpsertUsageRecord, DataLayerError>;
    async fn write_batch(&self, records: Vec<UpsertUsageRecord>) -> Result<(), DataLayerError>;
    async fn complete_success(self: Box<Self>);
    async fn complete_cancelled(self: Box<Self>);
    async fn enqueue_fallback(self: Box<Self>);
}

pub(super) struct FirstBytePersistenceJob<T> {
    pub(super) runtime: UsageRuntime,
    pub(super) data: T,
    pub(super) direct_event: UsageEvent,
    pub(super) fallback_event: UsageEvent,
    pub(super) request_id: String,
    pub(super) generation: u64,
    pub(super) marker_guard: FirstByteMarkerGuard,
    pub(super) completion: Option<tokio::sync::oneshot::Sender<()>>,
    pub(super) ordered_completion: Option<OrderedLifecycleCompletion>,
}

#[async_trait]
impl<T> FirstBytePersistenceItem for FirstBytePersistenceJob<T>
where
    T: UsageRuntimeAccess + Clone + 'static,
{
    fn batch_identity(&self) -> Option<usize> {
        (self.data.has_usage_writer()
            && self.data.supports_first_byte_usage_fast_path()
            && UsageRecordWriter::supports_first_byte_usage_batch(&self.data))
        .then(|| UsageRecordWriter::first_byte_usage_writer_identity(&self.data))
        .flatten()
    }

    async fn is_current(&self) -> bool {
        self.runtime
            .lifecycle_coalescer
            .first_byte_is_current(&self.request_id, self.generation)
            .await
    }

    fn build_record(&self) -> Result<UpsertUsageRecord, DataLayerError> {
        build_upsert_usage_record_from_event(&self.direct_event)
    }

    async fn write_batch(&self, records: Vec<UpsertUsageRecord>) -> Result<(), DataLayerError> {
        if let Some(gate) = &self.runtime.worker_record_gate {
            let _permit = gate.acquire().await;
            self.data.upsert_first_byte_usage_records(records).await
        } else {
            self.data.upsert_first_byte_usage_records(records).await
        }
    }

    async fn complete_success(self: Box<Self>) {
        let Self {
            runtime,
            request_id,
            generation,
            mut marker_guard,
            completion,
            ordered_completion,
            ..
        } = *self;
        runtime
            .first_byte_persistence
            .state
            .direct_succeeded_total
            .fetch_add(1, Ordering::AcqRel);
        runtime
            .lifecycle_coalescer
            .complete_first_byte(&request_id, generation)
            .await;
        marker_guard.disarm();
        if let Some(completion) = completion {
            let _ = completion.send(());
        }
        if let Some(completion) = ordered_completion {
            completion.complete();
        }
    }

    async fn complete_cancelled(self: Box<Self>) {
        let Self {
            runtime,
            request_id,
            generation,
            mut marker_guard,
            completion,
            ordered_completion,
            ..
        } = *self;
        runtime
            .first_byte_persistence
            .state
            .cancelled_total
            .fetch_add(1, Ordering::AcqRel);
        // Keep the coalescer marker intact when a terminal event won the race. A later first-byte
        // event is allowed to retry only after the existing generation is explicitly rolled back.
        let _ = generation;
        marker_guard.disarm();
        if let Some(completion) = completion {
            let _ = completion.send(());
        }
        if let Some(ordered_completion) = ordered_completion {
            warn!(
                event_name = "usage_ordered_first_byte_cancelled",
                log_type = "ops",
                request_id,
                fallback = "drop_first_byte_only",
                "an ordered first-byte transition was cancelled; allowing its terminal barrier to advance"
            );
            ordered_completion.complete();
        }
    }

    async fn enqueue_fallback(self: Box<Self>) {
        let Self {
            runtime,
            data,
            direct_event: _,
            fallback_event,
            request_id,
            generation,
            mut marker_guard,
            completion,
            ordered_completion,
            ..
        } = *self;
        if let Some(ordered_completion) = ordered_completion {
            let degraded = runtime
                .first_byte_persistence
                .state
                .fallback_failed_total
                .fetch_add(1, Ordering::AcqRel)
                + 1;
            if should_log_usage_retry_counter(degraded) {
                warn!(
                    event_name = "usage_ordered_first_byte_degraded",
                    log_type = "ops",
                    request_id,
                    degraded_total = degraded,
                    fallback = "drop_first_byte_only",
                    "ordered first-byte persistence degraded so terminal usage can continue"
                );
            }
            runtime
                .lifecycle_coalescer
                .complete_first_byte(&request_id, generation)
                .await;
            marker_guard.disarm();
            if let Some(completion) = completion {
                let _ = completion.send(());
            }
            ordered_completion.complete();
            return;
        }
        enqueue_first_byte_fallback(runtime, data, fallback_event, request_id, generation).await;
        marker_guard.disarm();
        if let Some(completion) = completion {
            let _ = completion.send(());
        }
    }
}

pub(super) async fn enqueue_first_byte_fallback<T>(
    runtime: UsageRuntime,
    data: T,
    event: UsageEvent,
    request_id: String,
    generation: u64,
) where
    T: UsageRuntimeAccess,
{
    if !runtime
        .lifecycle_coalescer
        .first_byte_is_current(&request_id, generation)
        .await
    {
        runtime
            .first_byte_persistence
            .state
            .cancelled_total
            .fetch_add(1, Ordering::AcqRel);
        return;
    }
    if runtime.enqueue_lifecycle_event(&data, event).await {
        runtime
            .first_byte_persistence
            .state
            .fallback_accepted_total
            .fetch_add(1, Ordering::AcqRel);
        runtime
            .lifecycle_coalescer
            .complete_first_byte(&request_id, generation)
            .await;
    } else {
        runtime
            .first_byte_persistence
            .state
            .fallback_failed_total
            .fetch_add(1, Ordering::AcqRel);
        runtime
            .lifecycle_coalescer
            .rollback_first_byte(&request_id, generation)
            .await;
    }
}

#[derive(Debug)]
pub(super) struct FirstBytePersistenceDispatcher {
    pub(super) sender: Option<mpsc::Sender<Box<dyn FirstBytePersistenceItem>>>,
    pub(super) state: Arc<FirstBytePersistenceState>,
}

impl FirstBytePersistenceDispatcher {
    pub(super) fn disabled() -> Arc<Self> {
        Arc::new(Self {
            sender: None,
            state: Arc::new(FirstBytePersistenceState::default()),
        })
    }

    pub(super) fn spawn(config: &UsageRuntimeConfig, tasks: &UsageBackgroundTasks) -> Arc<Self> {
        if !config.enabled || !config.queue_lifecycle_events {
            return Self::disabled();
        }
        let capacity = config
            .enqueue_retry_buffer_capacity
            .clamp(1_024, FIRST_BYTE_PERSISTENCE_MAX_BUFFER);
        let concurrency = config
            .worker_record_concurrency_limit
            .unwrap_or(FIRST_BYTE_PERSISTENCE_DEFAULT_CONCURRENCY)
            .clamp(1, 256);
        let state = Arc::new(FirstBytePersistenceState::new(capacity));
        let (sender, receiver) = mpsc::channel(capacity);
        tasks.spawn(run_first_byte_persistence_dispatcher(
            receiver,
            concurrency,
            Arc::clone(&state),
        ));
        Arc::new(Self {
            sender: Some(sender),
            state,
        })
    }

    pub(super) async fn dispatch(&self, item: Box<dyn FirstBytePersistenceItem>) {
        let Some(sender) = &self.sender else {
            item.enqueue_fallback().await;
            return;
        };
        self.state.record_dispatched();
        if let Err(err) = sender.try_send(item) {
            self.state.record_finished();
            self.state.overflow_total.fetch_add(1, Ordering::AcqRel);
            err.into_inner().enqueue_fallback().await;
        }
    }
}

async fn run_first_byte_persistence_dispatcher(
    mut receiver: mpsc::Receiver<Box<dyn FirstBytePersistenceItem>>,
    concurrency: usize,
    state: Arc<FirstBytePersistenceState>,
) {
    let mut tasks = tokio::task::JoinSet::new();
    let batch_concurrency = concurrency.clamp(1, FIRST_BYTE_PERSISTENCE_MAX_BATCH_CONCURRENCY);
    let write_admission = Arc::new(tokio::sync::Semaphore::new(concurrency));
    while let Some(first) = receiver.recv().await {
        let mut batch = vec![first];
        while batch.len() < FIRST_BYTE_PERSISTENCE_BATCH_SIZE {
            while batch.len() < FIRST_BYTE_PERSISTENCE_BATCH_SIZE {
                match receiver.try_recv() {
                    Ok(item) => batch.push(item),
                    Err(mpsc::error::TryRecvError::Empty) => break,
                    Err(mpsc::error::TryRecvError::Disconnected) => break,
                }
            }
            if batch.len() >= FIRST_BYTE_PERSISTENCE_BATCH_SIZE {
                break;
            }
            match tokio::time::timeout(FIRST_BYTE_PERSISTENCE_BATCH_FLUSH_INTERVAL, receiver.recv())
                .await
            {
                Ok(Some(item)) => batch.push(item),
                Ok(None) | Err(_) => break,
            }
        }
        while tasks.len() >= batch_concurrency {
            report_first_byte_persistence_join(tasks.join_next().await);
        }
        state
            .max_batch_size
            .fetch_max(batch.len(), Ordering::AcqRel);
        let task_state = Arc::clone(&state);
        let batch_write_admission = Arc::clone(&write_admission);
        tasks.spawn(async move {
            process_first_byte_persistence_batch(
                batch,
                task_state,
                concurrency,
                batch_write_admission,
            )
            .await;
        });
        while let Some(result) = tasks.try_join_next() {
            report_first_byte_persistence_join(Some(result));
        }
    }
    while let Some(result) = tasks.join_next().await {
        report_first_byte_persistence_join(Some(result));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum FirstByteBatchKey {
    Shared(usize),
    Single(usize),
}

async fn process_first_byte_persistence_batch(
    batch: Vec<Box<dyn FirstBytePersistenceItem>>,
    state: Arc<FirstBytePersistenceState>,
    single_write_concurrency: usize,
    write_admission: Arc<tokio::sync::Semaphore>,
) {
    if batch.is_empty() {
        return;
    }
    state.batch_flush_total.fetch_add(1, Ordering::AcqRel);
    state.batch_records_total.fetch_add(
        u64::try_from(batch.len()).unwrap_or(u64::MAX),
        Ordering::AcqRel,
    );
    let _pending_guards = batch
        .iter()
        .map(|_| FirstBytePersistencePendingGuard {
            state: Arc::clone(&state),
        })
        .collect::<Vec<_>>();

    let mut groups = HashMap::<
        FirstByteBatchKey,
        Vec<(Box<dyn FirstBytePersistenceItem>, UpsertUsageRecord)>,
    >::new();

    for (index, item) in batch.into_iter().enumerate() {
        if !item.is_current().await {
            item.complete_cancelled().await;
            continue;
        }
        let record = match item.build_record() {
            Ok(record) => record,
            Err(err) => {
                warn!(
                    event_name = "usage_first_byte_upsert_build_failed",
                    log_type = "event",
                    error = %err,
                    "usage runtime failed to build a first-byte batch record"
                );
                state.direct_failed_total.fetch_add(1, Ordering::AcqRel);
                item.enqueue_fallback().await;
                continue;
            }
        };
        let key = item
            .batch_identity()
            .map(FirstByteBatchKey::Shared)
            .unwrap_or(FirstByteBatchKey::Single(index));
        groups.entry(key).or_default().push((item, record));
    }

    futures_util::stream::iter(groups.into_values())
        .for_each_concurrent(single_write_concurrency.max(1), |grouped| {
            let group_state = Arc::clone(&state);
            let group_write_admission = Arc::clone(&write_admission);
            async move {
                process_first_byte_persistence_group(grouped, group_state, group_write_admission)
                    .await;
            }
        })
        .await;
}

async fn process_first_byte_persistence_group(
    grouped: Vec<(Box<dyn FirstBytePersistenceItem>, UpsertUsageRecord)>,
    state: Arc<FirstBytePersistenceState>,
    write_admission: Arc<tokio::sync::Semaphore>,
) {
    let Some((leader, _)) = grouped.first() else {
        return;
    };
    // Repository batch contracts preserve input order for duplicate request IDs, matching
    // repeated single-row first-byte upserts and allowing later records to merge other fields.
    let records = grouped
        .iter()
        .map(|(_, record)| record.clone())
        .collect::<Vec<_>>();
    let record_count = records.len();
    let write_permit = write_admission
        .acquire_owned()
        .await
        .expect("first-byte write admission should remain open");
    let write_result =
        catch_usage_writer_panic("first-byte batch usage write", leader.write_batch(records)).await;
    drop(write_permit);
    match write_result {
        Ok(()) => {
            for (item, _) in grouped {
                item.complete_success().await;
            }
        }
        Err(err) => {
            state.batch_failed_total.fetch_add(1, Ordering::AcqRel);
            warn!(
                event_name = "usage_first_byte_upsert_batch_failed",
                log_type = "ops",
                records = record_count,
                error = %err,
                "usage runtime failed to persist a first-byte batch; falling back per item"
            );
            for (item, _) in grouped {
                state.direct_failed_total.fetch_add(1, Ordering::AcqRel);
                item.enqueue_fallback().await;
            }
        }
    }
}

fn report_first_byte_persistence_join(result: Option<Result<(), tokio::task::JoinError>>) {
    if let Some(Err(err)) = result {
        warn!(
            event_name = "usage_first_byte_persistence_task_failed",
            log_type = "ops",
            error = %err,
            "usage first-byte persistence task failed"
        );
    }
}
