mod capture;
mod concurrency;
mod dead_letter_transfer;
mod pressure;
mod read_budget;
mod records;

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aether_data_contracts::repository::settlement::{
    ReconcileUsagePolicyCostInput, StoredUsagePolicyCostReservation, StoredUsageSettlement,
    UsageSettlementInput,
};
use aether_data_contracts::repository::usage::{
    StoredRequestUsageAudit, UpsertUsageRecord, UsageBodyCaptureState,
};
use aether_data_contracts::DataLayerError;
use aether_runtime_state::{
    MemoryRuntimeStateConfig, RuntimeQueueEntry, RuntimeQueueReclaimConfig,
    RuntimeQueueReclaimPage, RuntimeQueueStats, RuntimeQueueStore, RuntimeState,
};
use async_trait::async_trait;
use tokio::sync::Notify;

use super::{
    build_usage_queue_worker_with_record_gate, usage_event_record_error_is_permanent,
    write_event_record, ManualProxyNodeCounter, UsageEventRecorder, UsageQueueWorker,
    UsageRecordWriter, UsageWorkerControl,
};
use crate::dead_letter_encoding::DeadLetterEncodingBudget;
use crate::event_capture_budget::EventCaptureMemoryBudget;
use crate::queue_read_budget::QueueReadBudget;
use crate::runtime::UsageWorkerRecordConcurrencyGate;
use crate::UsageBillingEventEnricher;
use crate::{
    UsageEvent, UsageEventData, UsageEventType, UsageQueue, UsageRuntimeConfig,
    UsageSettlementWriter,
};

#[derive(Default)]
struct TestUsageStore {
    records: Mutex<Vec<UpsertUsageRecord>>,
    settlements: Mutex<Vec<UsageSettlementInput>>,
    reconciliations: Mutex<Vec<ReconcileUsagePolicyCostInput>>,
    enrich_calls: Mutex<Vec<String>>,
    enrich_outcomes: Mutex<VecDeque<TestEnrichmentOutcome>>,
    manual_proxy_counter_calls: AtomicUsize,
}

enum TestEnrichmentOutcome {
    TimedOut,
    Unpriced,
    Priced { listed: f64, actual: f64 },
}

#[derive(Default)]
struct ControlledRecorder {
    entered: Notify,
    release: Notify,
    calls: AtomicUsize,
}

#[async_trait]
impl UsageEventRecorder for ControlledRecorder {
    async fn record_usage_event(&self, _event: &UsageEvent) -> Result<(), DataLayerError> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        self.entered.notify_one();
        self.release.notified().await;
        Ok(())
    }
}

#[derive(Default)]
struct SelectiveFailingRecorder {
    calls: Mutex<Vec<String>>,
}

enum CaptureRecordOutcome {
    RetryOnce,
    PermanentFailure,
    Wait,
}

struct CaptureBudgetRecorder {
    budget: Arc<EventCaptureMemoryBudget>,
    outcome: CaptureRecordOutcome,
    calls: AtomicUsize,
    entered: Notify,
}

#[async_trait]
impl UsageEventRecorder for CaptureBudgetRecorder {
    async fn record_usage_event(&self, event: &UsageEvent) -> Result<(), DataLayerError> {
        let call = self.calls.fetch_add(1, Ordering::AcqRel);
        assert_eq!(event.data.input_tokens, Some(4));
        assert_eq!(event.data.output_tokens, Some(6));
        assert_eq!(event.data.total_tokens, Some(10));
        assert_eq!(event.data.cache_read_input_tokens, Some(0));
        assert_eq!(event.data.actual_total_cost_usd, Some(0.123));
        let metadata = event.data.request_metadata.as_ref().expect("billing facts");
        assert_eq!(metadata["requested_reasoning_effort"], "high");
        assert_eq!(metadata["provider_service_tier"], "priority");
        assert_eq!(metadata["provider_actual_service_tier"], "default");
        if event.data.response_body.is_some() {
            let retained = self.budget.retained_bytes();
            assert!(retained > 0);
            let recorder_copy = event.clone();
            assert!(recorder_copy.data.response_body.is_some());
            assert!(self.budget.retained_bytes() > retained);
            drop(recorder_copy);
            assert_eq!(self.budget.retained_bytes(), retained);
        } else {
            assert_eq!(self.budget.retained_bytes(), 0);
            assert_eq!(
                event.data.response_body_state,
                Some(UsageBodyCaptureState::Truncated)
            );
        }
        self.entered.notify_one();
        match self.outcome {
            CaptureRecordOutcome::RetryOnce if call == 0 => Err(DataLayerError::TimedOut(
                "retry test database write".to_string(),
            )),
            CaptureRecordOutcome::RetryOnce => Ok(()),
            CaptureRecordOutcome::PermanentFailure => Err(DataLayerError::UnexpectedValue(
                "permanent capture test error".to_string(),
            )),
            CaptureRecordOutcome::Wait => std::future::pending().await,
        }
    }
}

async fn capture_budget_worker(
    budget_bytes: usize,
    outcome: CaptureRecordOutcome,
) -> (
    Arc<RuntimeState>,
    UsageQueueWorker,
    Arc<CaptureBudgetRecorder>,
) {
    let runner = Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let queue_runner: Arc<dyn RuntimeQueueStore> = runner.clone();
    let budget = Arc::new(EventCaptureMemoryBudget::new(budget_bytes));
    let recorder = Arc::new(CaptureBudgetRecorder {
        budget: Arc::clone(&budget),
        outcome,
        calls: AtomicUsize::new(0),
        entered: Notify::new(),
    });
    let config = UsageRuntimeConfig {
        enabled: true,
        stream_key: "usage:test:worker:capture".to_string(),
        consumer_group: "usage:test:worker:capture-group".to_string(),
        dlq_stream_key: "usage:test:worker:capture-dlq".to_string(),
        consumer_batch_size: 1,
        consumer_block_ms: 1,
        ..UsageRuntimeConfig::default()
    };
    let mut worker = UsageQueueWorker::new(queue_runner, recorder.clone(), config, None)
        .expect("worker should build");
    worker.capture_memory_budget = budget;
    worker.queue =
        worker
            .queue
            .with_dead_letter_encoding_budget(Arc::new(DeadLetterEncodingBudget::new(
                64 * 1024 * 1024,
                4,
            )));
    worker
        .queue
        .ensure_consumer_group()
        .await
        .expect("consumer group");
    (runner, worker, recorder)
}

fn captured_worker_event() -> UsageEvent {
    let mut event = sample_event();
    event.data.model = "gpt-5.6-sol".to_string();
    event.data.endpoint_api_format = Some("openai:responses".to_string());
    event.data.request_body = Some(serde_json::json!({"reasoning": {"effort": "high"}}));
    event.data.provider_request_body = Some(serde_json::json!({
        "model": "gpt-5.6-sol", "service_tier": "priority"
    }));
    event.data.response_body = Some(serde_json::json!({
        "service_tier": "Default", "output": "x".repeat(1024)
    }));
    event.data.cache_read_input_tokens = Some(0);
    event.data.actual_total_cost_usd = Some(0.123);
    event
}

#[derive(Default)]
struct SlowUsageStore {
    active: std::sync::atomic::AtomicUsize,
    max_active: std::sync::atomic::AtomicUsize,
    db_pressure: AtomicBool,
    records: Mutex<Vec<String>>,
}

struct ReadReclaimRaceProbeQueue {
    entry: RuntimeQueueEntry,
    read_calls: AtomicUsize,
    first_read_cancelled: AtomicBool,
    read_completed: AtomicUsize,
    release_read: Notify,
    reclaim_calls: AtomicUsize,
    reclaim_pages: Mutex<Option<VecDeque<Result<RuntimeQueueReclaimPage, DataLayerError>>>>,
    reclaim_cursors: Mutex<Vec<String>>,
    acked: AtomicBool,
    requested_counts: Mutex<Vec<usize>>,
    block_ack: AtomicBool,
    ack_entered: Notify,
    release_ack: Notify,
    block_reclaim: AtomicBool,
    reclaim_cancelled: AtomicBool,
}

impl ReadReclaimRaceProbeQueue {
    fn new(entry: RuntimeQueueEntry) -> Self {
        Self {
            entry,
            read_calls: AtomicUsize::new(0),
            first_read_cancelled: AtomicBool::new(false),
            read_completed: AtomicUsize::new(0),
            release_read: Notify::new(),
            reclaim_calls: AtomicUsize::new(0),
            reclaim_pages: Mutex::new(None),
            reclaim_cursors: Mutex::new(Vec::new()),
            acked: AtomicBool::new(false),
            requested_counts: Mutex::new(Vec::new()),
            block_ack: AtomicBool::new(false),
            ack_entered: Notify::new(),
            release_ack: Notify::new(),
            block_reclaim: AtomicBool::new(false),
            reclaim_cancelled: AtomicBool::new(false),
        }
    }
}

struct FirstReadDropGuard<'a> {
    cancelled: &'a AtomicBool,
    completed: bool,
}

impl Drop for FirstReadDropGuard<'_> {
    fn drop(&mut self) {
        if !self.completed {
            self.cancelled.store(true, Ordering::Release);
        }
    }
}

#[async_trait]
impl RuntimeQueueStore for ReadReclaimRaceProbeQueue {
    async fn ensure_consumer_group(
        &self,
        _stream: &str,
        _group: &str,
        _start_id: &str,
    ) -> Result<(), DataLayerError> {
        Ok(())
    }

    async fn append_fields_with_maxlen(
        &self,
        _stream: &str,
        _fields: &BTreeMap<String, String>,
        _maxlen: Option<usize>,
    ) -> Result<String, DataLayerError> {
        Ok("0-0".to_string())
    }

    async fn read_group(
        &self,
        _stream: &str,
        _group: &str,
        _consumer: &str,
        count: usize,
        _block_ms: Option<u64>,
    ) -> Result<Vec<RuntimeQueueEntry>, DataLayerError> {
        let call_index = self.read_calls.fetch_add(1, Ordering::AcqRel);
        self.requested_counts
            .lock()
            .expect("requested counts lock")
            .push(count);
        let mut first_read_guard = (call_index == 0).then(|| FirstReadDropGuard {
            cancelled: &self.first_read_cancelled,
            completed: false,
        });
        self.release_read.notified().await;
        if let Some(guard) = first_read_guard.as_mut() {
            guard.completed = true;
        }
        self.read_completed.fetch_add(1, Ordering::AcqRel);
        Ok((call_index == 0)
            .then(|| self.entry.clone())
            .into_iter()
            .collect())
    }

    async fn claim_stale(
        &self,
        _stream: &str,
        _group: &str,
        _consumer: &str,
        _start_id: &str,
        _config: RuntimeQueueReclaimConfig,
    ) -> Result<Vec<RuntimeQueueEntry>, DataLayerError> {
        self.reclaim_calls.fetch_add(1, Ordering::AcqRel);
        Ok((!self.acked.load(Ordering::Acquire))
            .then(|| self.entry.clone())
            .into_iter()
            .collect())
    }

    async fn claim_stale_page(
        &self,
        stream: &str,
        group: &str,
        consumer: &str,
        start_id: &str,
        config: RuntimeQueueReclaimConfig,
    ) -> Result<RuntimeQueueReclaimPage, DataLayerError> {
        self.reclaim_cursors
            .lock()
            .expect("reclaim cursors lock")
            .push(start_id.to_string());
        if self.block_reclaim.load(Ordering::Acquire) {
            let _guard = FirstReadDropGuard {
                cancelled: &self.reclaim_cancelled,
                completed: false,
            };
            return std::future::pending().await;
        }
        let scripted = self
            .reclaim_pages
            .lock()
            .expect("reclaim pages lock")
            .as_mut()
            .map(|pages| pages.pop_front().expect("scripted reclaim page"));
        if let Some(page) = scripted {
            self.reclaim_calls.fetch_add(1, Ordering::AcqRel);
            return page;
        }
        Ok(RuntimeQueueReclaimPage {
            next_start_id: "0-0".to_string(),
            entries: self
                .claim_stale(stream, group, consumer, start_id, config)
                .await?,
            deleted_ids: Vec::new(),
        })
    }

    async fn ack(
        &self,
        _stream: &str,
        _group: &str,
        ids: &[String],
    ) -> Result<usize, DataLayerError> {
        if self.block_ack.load(Ordering::Acquire) {
            self.ack_entered.notify_one();
            self.release_ack.notified().await;
        }
        if ids.iter().any(|id| id == &self.entry.id) {
            self.acked.store(true, Ordering::Release);
            Ok(1)
        } else {
            Ok(0)
        }
    }

    async fn delete(&self, _stream: &str, ids: &[String]) -> Result<usize, DataLayerError> {
        Ok(ids.len())
    }

    async fn stats(
        &self,
        _stream: &str,
        _group: Option<&str>,
    ) -> Result<RuntimeQueueStats, DataLayerError> {
        Ok(RuntimeQueueStats::default())
    }
}

#[async_trait]
impl UsageRecordWriter for TestUsageStore {
    async fn upsert_usage_record(
        &self,
        record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, aether_data_contracts::DataLayerError> {
        self.records
            .lock()
            .expect("records lock")
            .push(record.clone());
        let mut stored = StoredRequestUsageAudit::new(
            "usage-1".to_string(),
            record.request_id,
            record.user_id,
            record.api_key_id,
            record.username,
            record.api_key_name,
            record.provider_name,
            record.model,
            record.target_model,
            record.provider_id,
            record.provider_endpoint_id,
            record.provider_api_key_id,
            record.request_type,
            record.api_format,
            record.api_family,
            record.endpoint_kind,
            record.endpoint_api_format,
            record.provider_api_family,
            record.provider_endpoint_kind,
            record.has_format_conversion.unwrap_or(false),
            record.is_stream.unwrap_or(false),
            record.input_tokens.unwrap_or_default() as i32,
            record.output_tokens.unwrap_or_default() as i32,
            record.total_tokens.unwrap_or_default() as i32,
            record.total_cost_usd.unwrap_or_default(),
            record.actual_total_cost_usd.unwrap_or_default(),
            record.status_code.map(i32::from),
            record.error_message,
            record.error_category,
            record.response_time_ms.map(|value| value as i32),
            record.first_byte_time_ms.map(|value| value as i32),
            record.status,
            record.billing_status,
            record
                .created_at_unix_ms
                .unwrap_or(record.updated_at_unix_secs) as i64,
            record.updated_at_unix_secs as i64,
            record.finalized_at_unix_secs.map(|value| value as i64),
        )
        .expect("stored usage should build");
        stored.request_metadata = record.request_metadata;
        Ok(Some(stored))
    }
}

#[async_trait]
impl UsageSettlementWriter for TestUsageStore {
    fn has_usage_settlement_writer(&self) -> bool {
        true
    }

    async fn reconcile_usage_policy_cost(
        &self,
        input: ReconcileUsagePolicyCostInput,
    ) -> Result<Option<StoredUsagePolicyCostReservation>, DataLayerError> {
        self.reconciliations
            .lock()
            .expect("reconciliations lock")
            .push(input);
        Ok(None)
    }

    async fn settle_usage(
        &self,
        input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, aether_data_contracts::DataLayerError> {
        self.settlements
            .lock()
            .expect("settlements lock")
            .push(input);
        Ok(None)
    }
}

#[async_trait]
impl ManualProxyNodeCounter for TestUsageStore {
    async fn increment_manual_proxy_node_requests(
        &self,
        _node_id: &str,
        _total_delta: i64,
        _failed_delta: i64,
        _latency_ms: Option<i64>,
    ) -> Result<(), aether_data_contracts::DataLayerError> {
        self.manual_proxy_counter_calls
            .fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
}

#[async_trait]
impl UsageBillingEventEnricher for TestUsageStore {
    async fn enrich_usage_event(&self, event: &mut UsageEvent) -> Result<(), DataLayerError> {
        self.enrich_calls
            .lock()
            .expect("enrich calls lock")
            .push(event.request_id.clone());
        match self
            .enrich_outcomes
            .lock()
            .expect("enrich outcomes lock")
            .pop_front()
        {
            Some(TestEnrichmentOutcome::TimedOut) => {
                return Err(DataLayerError::TimedOut("test pricing lookup".to_string()));
            }
            Some(TestEnrichmentOutcome::Unpriced) => return Ok(()),
            Some(TestEnrichmentOutcome::Priced { listed, actual }) => {
                event.data.total_cost_usd = Some(listed);
                event.data.actual_total_cost_usd = Some(actual);
                return Ok(());
            }
            None => {}
        }
        event.data.total_cost_usd = Some(0.456);
        Ok(())
    }
}

impl crate::runtime::UsageRuntimeAccess for TestUsageStore {
    fn has_usage_writer(&self) -> bool {
        true
    }

    fn has_usage_worker_queue(&self) -> bool {
        true
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>> {
        None
    }
}

#[async_trait]
impl UsageRecordWriter for SlowUsageStore {
    async fn upsert_usage_record(
        &self,
        record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        let active = self
            .active
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        self.max_active
            .fetch_max(active, std::sync::atomic::Ordering::AcqRel);
        tokio::time::sleep(Duration::from_millis(30)).await;
        self.records
            .lock()
            .expect("records lock")
            .push(record.request_id.clone());
        self.active
            .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        Ok(None)
    }
}

#[async_trait]
impl UsageSettlementWriter for SlowUsageStore {
    fn has_usage_settlement_writer(&self) -> bool {
        false
    }

    async fn settle_usage(
        &self,
        _input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl ManualProxyNodeCounter for SlowUsageStore {
    async fn increment_manual_proxy_node_requests(
        &self,
        _node_id: &str,
        _total_delta: i64,
        _failed_delta: i64,
        _latency_ms: Option<i64>,
    ) -> Result<(), DataLayerError> {
        Ok(())
    }
}

#[async_trait]
impl UsageBillingEventEnricher for SlowUsageStore {
    async fn enrich_usage_event(&self, _event: &mut UsageEvent) -> Result<(), DataLayerError> {
        Ok(())
    }
}

impl crate::runtime::UsageRuntimeAccess for SlowUsageStore {
    fn has_usage_writer(&self) -> bool {
        true
    }

    fn has_usage_worker_queue(&self) -> bool {
        true
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>> {
        None
    }

    fn usage_worker_should_defer_for_database_pressure(&self) -> bool {
        self.db_pressure.load(Ordering::Acquire)
    }
}

#[async_trait]
impl UsageEventRecorder for SelectiveFailingRecorder {
    async fn record_usage_event(&self, event: &UsageEvent) -> Result<(), DataLayerError> {
        self.calls
            .lock()
            .expect("calls lock")
            .push(event.request_id.clone());
        if event.request_id == "req-worker-poison" {
            return Err(DataLayerError::UnexpectedValue(
                "permanent test error".to_string(),
            ));
        }
        Ok(())
    }
}

fn sample_event() -> UsageEvent {
    UsageEvent::new(
        UsageEventType::Completed,
        "req-worker-123".to_string(),
        UsageEventData {
            user_id: Some("user-worker-123".to_string()),
            api_key_id: Some("api-key-worker-123".to_string()),
            provider_name: "openai".to_string(),
            provider_id: Some("provider-worker-123".to_string()),
            provider_endpoint_id: Some("endpoint-worker-123".to_string()),
            provider_api_key_id: Some("provider-key-worker-123".to_string()),
            model: "gpt-5".to_string(),
            api_format: Some("openai:chat".to_string()),
            endpoint_api_format: Some("openai:chat".to_string()),
            is_stream: Some(false),
            status_code: Some(200),
            input_tokens: Some(4),
            output_tokens: Some(6),
            total_tokens: Some(10),
            response_time_ms: Some(52),
            ..UsageEventData::default()
        },
    )
}

fn receive_budget_worker_config() -> UsageRuntimeConfig {
    UsageRuntimeConfig {
        consumer_batch_size: 128,
        consumer_block_ms: 60_000,
        reclaim_interval_ms: 60_000,
        queue_payload_max_bytes: 4096,
        ..UsageRuntimeConfig::default()
    }
}
