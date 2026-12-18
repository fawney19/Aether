use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use aether_data_contracts::DataLayerError;
use aether_runtime_state::{
    RuntimeQueueEntry, RuntimeQueueReclaimConfig, RuntimeQueueReclaimPage, RuntimeQueueStats,
    RuntimeQueueStore, RuntimeQueueTransferOutcome,
};

use super::config::UsageRuntimeConfig;
use super::event::{EncodedUsageEvent, UsageEvent};
use crate::dead_letter_encoding::{shared_dead_letter_encoding_budget, DeadLetterEncodingBudget};
use crate::queue_read_budget::{shared_queue_read_budget, QueueReadBudget, QueueReadReservation};

static PAYLOAD_DOWNGRADED_TOTAL: AtomicU64 = AtomicU64::new(0);
static PAYLOAD_REJECTED_TOTAL: AtomicU64 = AtomicU64::new(0);

pub(crate) fn payload_encoding_totals() -> (u64, u64) {
    (
        PAYLOAD_DOWNGRADED_TOTAL.load(Ordering::Relaxed),
        PAYLOAD_REJECTED_TOTAL.load(Ordering::Relaxed),
    )
}

pub(crate) fn is_permanent_enqueue_error(error: &DataLayerError) -> bool {
    matches!(error, DataLayerError::InvalidInput(_))
}

#[derive(Clone)]
pub struct UsageQueue {
    runner: Arc<dyn RuntimeQueueStore>,
    config: UsageRuntimeConfig,
    stream: String,
    group: String,
    dlq_stream: String,
    read_budget: Arc<QueueReadBudget>,
    dead_letter_encoding_budget: Arc<DeadLetterEncodingBudget>,
}

#[derive(Debug)]
pub(crate) enum UsageDeadLetterOutcome {
    Transferred {
        destination_id: String,
        acked: usize,
    },
    Appended {
        destination_id: String,
    },
    NotPending,
    EncodingDeferred {
        error: DataLayerError,
    },
}

pub(crate) struct ReservedUsageReadBatch {
    pub(crate) entries: Vec<RuntimeQueueEntry>,
    pub(crate) requested_count: usize,
    // Keep last: batch data must be dropped before its reservation is returned.
    pub(crate) reservation: QueueReadReservation,
}

pub(crate) struct ReservedUsageReclaimPage {
    pub(crate) page: RuntimeQueueReclaimPage,
    pub(crate) reservation: QueueReadReservation,
}

impl UsageQueue {
    pub fn new(
        runner: Arc<dyn RuntimeQueueStore>,
        config: UsageRuntimeConfig,
    ) -> Result<Self, DataLayerError> {
        config.validate()?;
        Ok(Self {
            runner,
            stream: config.stream_key.clone(),
            group: config.consumer_group.clone(),
            dlq_stream: config.dlq_stream_key.clone(),
            config,
            read_budget: shared_queue_read_budget(),
            dead_letter_encoding_budget: shared_dead_letter_encoding_budget(),
        })
    }

    #[cfg(test)]
    pub(crate) fn with_read_budget(mut self, read_budget: Arc<QueueReadBudget>) -> Self {
        self.read_budget = read_budget;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_dead_letter_encoding_budget(
        mut self,
        budget: Arc<DeadLetterEncodingBudget>,
    ) -> Self {
        self.dead_letter_encoding_budget = budget;
        self
    }

    pub async fn ensure_consumer_group(&self) -> Result<(), DataLayerError> {
        self.runner
            .ensure_consumer_group(&self.stream, &self.group, "0-0")
            .await
    }

    pub async fn enqueue(&self, event: &UsageEvent) -> Result<String, DataLayerError> {
        let encoded = self.encode_event(event)?;
        self.enqueue_encoded(encoded).await
    }

    pub(crate) async fn enqueue_encoded(
        &self,
        encoded: EncodedUsageEvent,
    ) -> Result<String, DataLayerError> {
        self.runner
            .append_fields_with_maxlen(
                &self.stream,
                &encoded.fields,
                Some(self.config.stream_maxlen),
            )
            .await
    }

    pub(crate) fn validate_event(&self, event: &UsageEvent) -> Result<(), DataLayerError> {
        self.encode_event(event).map(|_| ())
    }

    pub(crate) fn encode_event(
        &self,
        event: &UsageEvent,
    ) -> Result<EncodedUsageEvent, DataLayerError> {
        let encoded = match event.to_bounded_stream_fields(self.config.queue_payload_max_bytes) {
            Ok(encoded) => encoded,
            Err(error) => {
                if is_permanent_enqueue_error(&error) {
                    PAYLOAD_REJECTED_TOTAL.fetch_add(1, Ordering::Relaxed);
                }
                return Err(error);
            }
        };
        if encoded.diagnostics_omitted {
            PAYLOAD_DOWNGRADED_TOTAL.fetch_add(1, Ordering::Relaxed);
        }
        Ok(encoded)
    }

    pub async fn read_group(
        &self,
        consumer: &str,
    ) -> Result<Vec<RuntimeQueueEntry>, DataLayerError> {
        self.runner
            .read_group(
                &self.stream,
                &self.group,
                consumer,
                self.config.consumer_batch_size.max(1),
                Some(self.config.consumer_block_ms.max(1)),
            )
            .await
    }

    /// Workers retain this lease through processing. The public Vec API remains
    /// compatible, but cannot preserve a reservation after returning its entries.
    pub(crate) async fn read_group_reserved(
        &self,
        consumer: &str,
    ) -> Result<ReservedUsageReadBatch, DataLayerError> {
        let (requested_count, mut reservation) = self
            .read_budget
            .reserve(
                self.config.consumer_batch_size,
                self.config.queue_payload_max_bytes,
            )
            .await?;
        let entries = self
            .runner
            .read_group(
                &self.stream,
                &self.group,
                consumer,
                requested_count,
                Some(self.config.consumer_block_ms.max(1)),
            )
            .await?;
        reservation.observe_entries(&entries, self.config.queue_payload_max_bytes);
        Ok(ReservedUsageReadBatch {
            entries,
            requested_count,
            reservation,
        })
    }

    pub async fn claim_stale(
        &self,
        consumer: &str,
        start_id: &str,
    ) -> Result<Vec<RuntimeQueueEntry>, DataLayerError> {
        Ok(self.claim_stale_page(consumer, start_id).await?.entries)
    }

    pub async fn claim_stale_page(
        &self,
        consumer: &str,
        start_id: &str,
    ) -> Result<RuntimeQueueReclaimPage, DataLayerError> {
        self.runner
            .claim_stale_page(
                &self.stream,
                &self.group,
                consumer,
                start_id,
                RuntimeQueueReclaimConfig {
                    min_idle_ms: self.config.reclaim_idle_ms,
                    count: self.config.reclaim_count,
                },
            )
            .await
    }

    pub(crate) async fn claim_stale_page_reserved(
        &self,
        consumer: &str,
        start_id: &str,
    ) -> Result<ReservedUsageReclaimPage, DataLayerError> {
        let (requested_count, mut reservation) = self
            .read_budget
            .reserve(
                self.config.reclaim_count,
                self.config.queue_payload_max_bytes,
            )
            .await?;
        let page = self
            .runner
            .claim_stale_page(
                &self.stream,
                &self.group,
                consumer,
                start_id,
                RuntimeQueueReclaimConfig {
                    min_idle_ms: self.config.reclaim_idle_ms,
                    count: requested_count,
                },
            )
            .await?;
        reservation.observe_entries(&page.entries, self.config.queue_payload_max_bytes);
        Ok(ReservedUsageReclaimPage { page, reservation })
    }

    pub async fn ack_and_delete(&self, ids: &[String]) -> Result<(), DataLayerError> {
        self.ack_and_delete_counted(ids).await.map(|_| ())
    }

    pub(crate) async fn ack_and_delete_counted(
        &self,
        ids: &[String],
    ) -> Result<usize, DataLayerError> {
        let acked = self.runner.ack(&self.stream, &self.group, ids).await?;
        self.runner.delete(&self.stream, ids).await?;
        Ok(acked)
    }

    pub async fn push_dead_letter(
        &self,
        entry: &RuntimeQueueEntry,
        error: &str,
    ) -> Result<String, DataLayerError> {
        let reservation = self.dead_letter_encoding_budget.try_reserve(entry, error)?;
        let encoded = reservation
            .encode_owned(entry.clone(), error.to_string())
            .await?;
        self.runner
            .append_fields_with_maxlen(&self.dlq_stream, &encoded.fields, None)
            .await
    }

    pub(crate) async fn transfer_dead_letter_owned(
        &self,
        entry: RuntimeQueueEntry,
        error: String,
    ) -> Result<UsageDeadLetterOutcome, DataLayerError> {
        let reservation = match self.dead_letter_encoding_budget.try_reserve(&entry, &error) {
            Ok(reservation) => reservation,
            Err(error) => return Ok(UsageDeadLetterOutcome::EncodingDeferred { error }),
        };
        let encoded = match reservation.encode_owned(entry, error).await {
            Ok(encoded) => encoded,
            Err(error) => return Ok(UsageDeadLetterOutcome::EncodingDeferred { error }),
        };
        match self
            .runner
            .try_transfer_pending_to_stream(
                &self.stream,
                &self.group,
                &encoded.entry_id,
                &self.dlq_stream,
                &encoded.fields,
            )
            .await?
        {
            Some(RuntimeQueueTransferOutcome::Transferred {
                destination_id,
                acked,
                ..
            }) => Ok(UsageDeadLetterOutcome::Transferred {
                destination_id,
                acked,
            }),
            Some(RuntimeQueueTransferOutcome::NotPending) => Ok(UsageDeadLetterOutcome::NotPending),
            None => Ok(UsageDeadLetterOutcome::Appended {
                destination_id: self
                    .runner
                    .append_fields_with_maxlen(&self.dlq_stream, &encoded.fields, None)
                    .await?,
            }),
        }
    }

    pub async fn stats(&self) -> Result<RuntimeQueueStats, DataLayerError> {
        self.runner.stats(&self.stream, Some(&self.group)).await
    }

    pub async fn dlq_stats(&self) -> Result<RuntimeQueueStats, DataLayerError> {
        self.runner.stats(&self.dlq_stream, None).await
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(test)]
struct UsageQueueRuntimeSettings {
    command_timeout_ms: Option<u64>,
    read_block_ms: Option<u64>,
    read_count: usize,
}

#[cfg(test)]
fn usage_queue_runtime_settings(config: &UsageRuntimeConfig) -> UsageQueueRuntimeSettings {
    let read_block_ms = config.consumer_block_ms.max(1);
    let command_timeout_ms = read_block_ms.saturating_add(2_000).max(5_000);
    UsageQueueRuntimeSettings {
        command_timeout_ms: Some(command_timeout_ms),
        read_block_ms: Some(read_block_ms),
        read_count: config.consumer_batch_size.max(1),
    }
}
#[cfg(test)]
mod tests;
