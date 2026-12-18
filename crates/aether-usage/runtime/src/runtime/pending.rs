//! Batch pending records, isolate failing writes and limit concurrent retries.

use super::ordered::OrderedLifecycleCompletion;
use super::retry::usage_enqueue_retry_delay;
use super::{
    catch_usage_writer_panic, should_log_usage_retry_counter, UsageRuntime, UsageRuntimeAccess,
};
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

const PENDING_PERSISTENCE_MAX_BUFFER: usize = 65_536;
pub(super) const PENDING_PERSISTENCE_BATCH_SIZE: usize = 512;
const PENDING_PERSISTENCE_BATCH_FLUSH_INTERVAL: Duration = Duration::from_millis(1);
pub(super) const PENDING_PERSISTENCE_MAX_BATCH_CONCURRENCY: usize = 4;
pub(super) const PENDING_PERSISTENCE_SINGLE_WRITE_TARGET_CONCURRENCY: usize = 32;
// A single-write retry future keeps its slot across backoff. Combined with the
// four outer batch tasks, this bounds non-native writer retries at 32 globally.
pub(super) const PENDING_PERSISTENCE_SINGLE_WRITE_CONCURRENCY_PER_BATCH: usize =
    PENDING_PERSISTENCE_SINGLE_WRITE_TARGET_CONCURRENCY / PENDING_PERSISTENCE_MAX_BATCH_CONCURRENCY;
pub(super) const PENDING_PERSISTENCE_BATCH_RETRIES_BEFORE_ISOLATION: u64 = 2;
pub(super) const PENDING_PERSISTENCE_SINGLE_RETRIES_BEFORE_DEGRADE: u64 = 3;

#[derive(Debug, Default)]
pub(super) struct PendingPersistenceState {
    pub(super) capacity: usize,
    pub(super) pending: AtomicUsize,
    pub(super) max_pending: AtomicUsize,
    pub(super) batch_flush_total: AtomicU64,
    pub(super) batch_records_total: AtomicU64,
    pub(super) max_batch_size: AtomicUsize,
    pub(super) batch_failed_total: AtomicU64,
    pub(super) retried_total: AtomicU64,
    pub(super) overflow_total: AtomicU64,
}

impl PendingPersistenceState {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            capacity,
            ..Self::default()
        }
    }

    pub(super) fn record_dispatched(&self) -> usize {
        let pending = self.pending.fetch_add(1, Ordering::AcqRel) + 1;
        self.max_pending.fetch_max(pending, Ordering::AcqRel);
        pending
    }

    pub(super) fn record_finished(&self) {
        self.pending.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(super) struct PendingPersistenceGuard {
    pub(super) state: Arc<PendingPersistenceState>,
}

impl Drop for PendingPersistenceGuard {
    fn drop(&mut self) {
        self.state.record_finished();
    }
}

#[async_trait]
pub(super) trait PendingPersistenceItem: Send + Sync {
    fn request_id(&self) -> &str;
    fn batch_identity(&self) -> Option<usize>;
    fn build_record(&self) -> Result<UpsertUsageRecord, DataLayerError>;
    fn retry_delay(&self, attempts: u64) -> Duration;
    async fn write_batch(&self, records: Vec<UpsertUsageRecord>) -> Result<(), DataLayerError>;
    async fn complete_success(self: Box<Self>);
    fn complete_degraded(self: Box<Self>);

    async fn persist_reliably(
        self: Box<Self>,
        mut record: Option<UpsertUsageRecord>,
        state: Arc<PendingPersistenceState>,
        mut attempts: u64,
    ) {
        loop {
            if record.is_none() {
                match self.build_record() {
                    Ok(built) => record = Some(built),
                    Err(err) => {
                        attempts = attempts.saturating_add(1);
                        state.retried_total.fetch_add(1, Ordering::AcqRel);
                        if attempts >= PENDING_PERSISTENCE_SINGLE_RETRIES_BEFORE_DEGRADE {
                            state.overflow_total.fetch_add(1, Ordering::AcqRel);
                            warn!(
                                event_name = "usage_pending_record_build_degraded",
                                log_type = "ops",
                                request_id = %self.request_id(),
                                retry_attempts = attempts,
                                error = %err,
                                fallback = "drop_pending_only",
                                "usage pending record build exhausted its bounded retry budget"
                            );
                            self.complete_degraded();
                            return;
                        }
                        let delay = self.retry_delay(attempts);
                        warn!(
                            event_name = "usage_pending_record_build_retry",
                            log_type = "ops",
                            request_id = %self.request_id(),
                            retry_attempt = attempts,
                            retry_delay_ms = delay.as_millis() as u64,
                            error = %err,
                            fallback = "fail_closed_retry",
                            "usage pending record build failed; keeping later phases blocked"
                        );
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                }
            }
            let current = record
                .as_ref()
                .expect("pending retry record should be available")
                .clone();
            match catch_usage_writer_panic(
                "pending single usage write",
                self.write_batch(vec![current]),
            )
            .await
            {
                Ok(()) => {
                    self.complete_success().await;
                    return;
                }
                Err(err) => {
                    attempts = attempts.saturating_add(1);
                    state.batch_failed_total.fetch_add(1, Ordering::AcqRel);
                    state.retried_total.fetch_add(1, Ordering::AcqRel);
                    if attempts >= PENDING_PERSISTENCE_SINGLE_RETRIES_BEFORE_DEGRADE {
                        state.overflow_total.fetch_add(1, Ordering::AcqRel);
                        warn!(
                            event_name = "usage_pending_single_degraded",
                            log_type = "ops",
                            request_id = %self.request_id(),
                            retry_attempts = attempts,
                            error = %err,
                            fallback = "drop_pending_only",
                            "usage pending persistence exhausted its bounded retry budget"
                        );
                        self.complete_degraded();
                        return;
                    }
                    let delay = self.retry_delay(attempts);
                    if should_log_usage_retry_counter(attempts) {
                        warn!(
                            event_name = "usage_pending_single_retry",
                            log_type = "ops",
                            request_id = %self.request_id(),
                            retry_attempt = attempts,
                            retry_delay_ms = delay.as_millis() as u64,
                            error = %err,
                            fallback = "isolated_reliable_retry",
                            "usage pending write failed; retrying without releasing later phases"
                        );
                    }
                    tokio::time::sleep(delay).await;
                }
            }
        }
    }
}

pub(super) struct PendingPersistenceJob<T> {
    pub(super) runtime: UsageRuntime,
    pub(super) data: T,
    pub(super) event: UsageEvent,
    pub(super) request_id: String,
    pub(super) ordered_completion: OrderedLifecycleCompletion,
}

#[async_trait]
impl<T> PendingPersistenceItem for PendingPersistenceJob<T>
where
    T: UsageRuntimeAccess + Clone + 'static,
{
    fn request_id(&self) -> &str {
        &self.request_id
    }

    fn batch_identity(&self) -> Option<usize> {
        (self.data.has_usage_writer()
            && UsageRecordWriter::supports_pending_usage_batch(&self.data))
        .then(|| UsageRecordWriter::pending_usage_writer_identity(&self.data))
        .flatten()
    }

    fn build_record(&self) -> Result<UpsertUsageRecord, DataLayerError> {
        build_upsert_usage_record_from_event(&self.event)
    }

    fn retry_delay(&self, attempts: u64) -> Duration {
        usage_enqueue_retry_delay(&self.runtime.config, attempts)
    }

    async fn write_batch(&self, records: Vec<UpsertUsageRecord>) -> Result<(), DataLayerError> {
        if let Some(gate) = &self.runtime.worker_record_gate {
            let _permit = gate.acquire().await;
            self.data.upsert_pending_usage_records(records).await
        } else {
            self.data.upsert_pending_usage_records(records).await
        }
    }

    async fn complete_success(self: Box<Self>) {
        self.ordered_completion.complete();
    }

    fn complete_degraded(self: Box<Self>) {
        self.ordered_completion.complete();
    }
}

pub(super) struct PendingPersistenceEnvelope {
    pub(super) item: Box<dyn PendingPersistenceItem>,
    pub(super) _pending_guard: PendingPersistenceGuard,
}

#[derive(Debug)]
pub(super) struct PendingPersistenceDispatcher {
    pub(super) sender: Option<mpsc::Sender<PendingPersistenceEnvelope>>,
    pub(super) state: Arc<PendingPersistenceState>,
}

impl PendingPersistenceDispatcher {
    pub(super) fn disabled() -> Arc<Self> {
        Arc::new(Self {
            sender: None,
            state: Arc::new(PendingPersistenceState::default()),
        })
    }

    pub(super) fn spawn(config: &UsageRuntimeConfig, tasks: &UsageBackgroundTasks) -> Arc<Self> {
        if !config.enabled {
            return Self::disabled();
        }
        let capacity = config
            .enqueue_retry_buffer_capacity
            .clamp(1_024, PENDING_PERSISTENCE_MAX_BUFFER);
        let state = Arc::new(PendingPersistenceState::new(capacity));
        let (sender, receiver) = mpsc::channel(capacity);
        tasks.spawn(run_pending_persistence_dispatcher(
            receiver,
            Arc::clone(&state),
        ));
        Arc::new(Self {
            sender: Some(sender),
            state,
        })
    }

    pub(super) fn dispatch(&self, item: Box<dyn PendingPersistenceItem>) {
        let pending = self.state.record_dispatched();
        let envelope = PendingPersistenceEnvelope {
            item,
            _pending_guard: PendingPersistenceGuard {
                state: Arc::clone(&self.state),
            },
        };
        let Some(sender) = &self.sender else {
            complete_degraded_pending_envelope(envelope);
            return;
        };
        match sender.try_send(envelope) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(envelope)) => {
                let overflow = self.state.overflow_total.fetch_add(1, Ordering::AcqRel) + 1;
                if should_log_usage_retry_counter(overflow) {
                    warn!(
                        event_name = "usage_pending_persistence_overflow",
                        log_type = "ops",
                        pending,
                        capacity = self.state.capacity,
                        overflow_total = overflow,
                        fallback = "drop_pending_only",
                        "usage pending persistence reached capacity; allowing later lifecycle phases to create the row"
                    );
                }
                complete_degraded_pending_envelope(envelope);
            }
            Err(mpsc::error::TrySendError::Closed(envelope)) => {
                self.state.overflow_total.fetch_add(1, Ordering::AcqRel);
                complete_degraded_pending_envelope(envelope);
            }
        }
    }
}

fn complete_degraded_pending_envelope(envelope: PendingPersistenceEnvelope) {
    let PendingPersistenceEnvelope {
        item,
        _pending_guard,
    } = envelope;
    item.complete_degraded();
    drop(_pending_guard);
}

async fn run_pending_persistence_dispatcher(
    mut receiver: mpsc::Receiver<PendingPersistenceEnvelope>,
    state: Arc<PendingPersistenceState>,
) {
    let mut tasks = tokio::task::JoinSet::new();
    loop {
        while tasks.len() >= PENDING_PERSISTENCE_MAX_BATCH_CONCURRENCY {
            report_pending_persistence_join(tasks.join_next().await);
        }
        let Some(first) = receiver.recv().await else {
            break;
        };
        let mut batch = vec![first];
        while batch.len() < PENDING_PERSISTENCE_BATCH_SIZE {
            while batch.len() < PENDING_PERSISTENCE_BATCH_SIZE {
                match receiver.try_recv() {
                    Ok(item) => batch.push(item),
                    Err(mpsc::error::TryRecvError::Empty) => break,
                    Err(mpsc::error::TryRecvError::Disconnected) => break,
                }
            }
            if batch.len() >= PENDING_PERSISTENCE_BATCH_SIZE {
                break;
            }
            match tokio::time::timeout(PENDING_PERSISTENCE_BATCH_FLUSH_INTERVAL, receiver.recv())
                .await
            {
                Ok(Some(item)) => batch.push(item),
                Ok(None) | Err(_) => break,
            }
        }
        state
            .max_batch_size
            .fetch_max(batch.len(), Ordering::AcqRel);
        let task_state = Arc::clone(&state);
        tasks.spawn(async move {
            process_pending_persistence_batch(batch, task_state).await;
        });
        while let Some(result) = tasks.try_join_next() {
            report_pending_persistence_join(Some(result));
        }
    }
    while let Some(result) = tasks.join_next().await {
        report_pending_persistence_join(Some(result));
    }
}

pub(super) async fn process_pending_persistence_batch(
    batch: Vec<PendingPersistenceEnvelope>,
    state: Arc<PendingPersistenceState>,
) {
    if batch.is_empty() {
        return;
    }
    state.batch_flush_total.fetch_add(1, Ordering::AcqRel);
    state.batch_records_total.fetch_add(
        u64::try_from(batch.len()).unwrap_or(u64::MAX),
        Ordering::AcqRel,
    );
    let mut items = batch.into_iter().map(Some).collect::<Vec<_>>();
    let mut groups = HashMap::<usize, Vec<(usize, UpsertUsageRecord)>>::new();
    let mut single_writes = Vec::<(PendingPersistenceEnvelope, Option<UpsertUsageRecord>)>::new();

    for (index, item) in items.iter_mut().enumerate() {
        let Some(envelope) = item.as_ref() else {
            continue;
        };
        let batch_identity = envelope.item.batch_identity();
        let record = match envelope.item.build_record() {
            Ok(record) => record,
            Err(err) => {
                warn!(
                    event_name = "usage_pending_upsert_build_failed",
                    log_type = "event",
                    request_id = %envelope.item.request_id(),
                    error = %err,
                    fallback = "isolated_reliable_retry",
                    "usage runtime failed to build a pending batch record"
                );
                if let Some(envelope) = item.take() {
                    single_writes.push((envelope, None));
                }
                continue;
            }
        };
        if let Some(identity) = batch_identity {
            groups.entry(identity).or_default().push((index, record));
        } else if let Some(envelope) = item.take() {
            single_writes.push((envelope, Some(record)));
        }
    }

    for (_, grouped) in groups {
        let Some(&(leader_index, _)) = grouped.first() else {
            continue;
        };
        let record_count = grouped.len();
        let records = grouped
            .iter()
            .map(|(_, record)| record.clone())
            .collect::<Vec<_>>();
        let mut attempts = 0_u64;
        let write_result = loop {
            let result = catch_usage_writer_panic(
                "pending batch usage write",
                items[leader_index]
                    .as_ref()
                    .expect("pending batch leader should remain available")
                    .item
                    .write_batch(records.clone()),
            )
            .await;
            match result {
                Ok(()) => break Ok(()),
                Err(err) => {
                    attempts = attempts.saturating_add(1);
                    state.batch_failed_total.fetch_add(1, Ordering::AcqRel);
                    state.retried_total.fetch_add(
                        u64::try_from(record_count).unwrap_or(u64::MAX),
                        Ordering::AcqRel,
                    );
                    if attempts >= PENDING_PERSISTENCE_BATCH_RETRIES_BEFORE_ISOLATION {
                        break Err(err);
                    }
                    let delay = items[leader_index]
                        .as_ref()
                        .expect("pending batch leader should remain available")
                        .item
                        .retry_delay(attempts);
                    warn!(
                        event_name = "usage_pending_upsert_batch_retry",
                        log_type = "ops",
                        records = record_count,
                        retry_attempt = attempts,
                        retry_delay_ms = delay.as_millis() as u64,
                        error = %err,
                        "usage pending batch failed; retrying without releasing later phases"
                    );
                    tokio::time::sleep(delay).await;
                }
            }
        };

        match write_result {
            Ok(()) => {
                for (index, _) in grouped {
                    if let Some(envelope) = items[index].take() {
                        envelope.item.complete_success().await;
                        drop(envelope._pending_guard);
                    }
                }
            }
            Err(err) => {
                warn!(
                    event_name = "usage_pending_upsert_batch_isolated",
                    log_type = "ops",
                    records = record_count,
                    retry_attempts = attempts,
                    error = %err,
                    fallback = "bounded_per_request_reliable_retry",
                    "usage pending batch repeatedly failed; isolating requests for reliable retry"
                );
                for (index, record) in grouped {
                    if let Some(envelope) = items[index].take() {
                        single_writes.push((envelope, Some(record)));
                    }
                }
            }
        }
    }

    futures_util::stream::iter(single_writes)
        .for_each_concurrent(
            PENDING_PERSISTENCE_SINGLE_WRITE_CONCURRENCY_PER_BATCH,
            |(envelope, record)| {
                let retry_state = Arc::clone(&state);
                async move {
                    let PendingPersistenceEnvelope {
                        item,
                        _pending_guard,
                    } = envelope;
                    item.persist_reliably(record, retry_state, 0).await;
                    drop(_pending_guard);
                }
            },
        )
        .await;
}

fn report_pending_persistence_join(result: Option<Result<(), tokio::task::JoinError>>) {
    if let Some(Err(err)) = result {
        warn!(
            event_name = "usage_pending_persistence_task_failed",
            log_type = "ops",
            error = %err,
            fallback = "advance_after_panicked_pending",
            "usage pending persistence task failed; releasing affected ordered admissions"
        );
    }
}
