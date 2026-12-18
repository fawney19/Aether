mod capacity;
mod capture_budget;
mod capture_policy;
mod coalescing;
mod delay;
mod delivery;
mod direct;
mod fallback;
mod first_byte;
mod ordering;
mod pending;
mod queue_payload;
mod retry;
mod shutdown;
mod stores;
mod submission;
mod supervisor;
mod terminal_capture;
mod terminal_payload;
mod terminal_worker;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use aether_contracts::{ExecutionPlan, ExecutionTelemetry, RequestBody};
use aether_data_contracts::repository::settlement::{StoredUsageSettlement, UsageSettlementInput};
use aether_data_contracts::repository::usage::{
    StoredRequestUsageAudit, UpsertUsageRecord, UsageBodyCaptureState,
};
use aether_data_contracts::DataLayerError;
use aether_runtime_state::{MemoryRuntimeStateConfig, RuntimeQueueStore, RuntimeState};
use async_trait::async_trait;
use serde_json::json;
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout, Duration};

use super::submission::{
    LifecycleAdmissionPermit, LifecycleSubmissionItem, LifecycleSubmissionPriority,
};
use super::terminal_seed::LifecycleTerminalUsageSeed;
use super::{
    LifecycleEventCoalescer, LifecycleSubmissionDispatcher, UsageBillingEventEnricher,
    UsageBodyCapturePolicy, UsageEnqueueRetryDispatcher, UsageRequestRecordLevel,
    UsageRuntimeAccess, UsageWorkerSupervisorState,
};
use crate::worker::ManualProxyNodeCounter;
use crate::worker::UsageWorkerObservation;
use crate::{
    apply_usage_body_capture_policy_to_event, build_lifecycle_usage_seed,
    build_terminal_usage_context_seed, SyncTerminalUsagePayloadSeed, TerminalUsageContextSeed,
    UsageEvent, UsageEventData, UsageEventType, UsageQueue, UsageRecordWriter, UsageRuntime,
    UsageRuntimeConfig, UsageSettlementWriter,
};
use aether_usage_contracts::capture::{preserve_provider_response_facts, preserve_request_facts};

fn terminal_test_plan(request_id: &str) -> ExecutionPlan {
    ExecutionPlan {
        target: Default::default(),
        request_id: request_id.to_string(),
        candidate_id: Some(format!("candidate-{request_id}")),
        provider_name: Some("openai".to_string()),
        provider_id: "provider-terminal-test".to_string(),
        endpoint_id: "endpoint-terminal-test".to_string(),
        key_id: "key-terminal-test".to_string(),
        method: "POST".to_string(),
        url: "https://example.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"model": "gpt-5"})),
        stream: false,
        client_api_format: "openai:responses".to_string(),
        provider_api_format: "openai:responses".to_string(),
        model_name: Some("gpt-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    }
}

fn sync_terminal_test_seeds(
    request_id: &str,
) -> (TerminalUsageContextSeed, SyncTerminalUsagePayloadSeed) {
    let plan = terminal_test_plan(request_id);
    (
        build_terminal_usage_context_seed(&plan, None),
        SyncTerminalUsagePayloadSeed {
            report_kind: "sync_completed".to_string(),
            status_code: 200,
            response_time_ms: Some(12),
            first_byte_time_ms: None,
            provider_response_headers: None,
            client_response_headers: None,
            provider_response_full: Some(json!({"id": request_id})),
            provider_response_body_state: None,
            client_response: Some(json!({"id": request_id})),
            client_response_body_state: None,
            standardized_usage: None,
            capture_metadata: None,
        },
    )
}

struct TestLifecycleSubmissionItem {
    request_id: String,
    priority: LifecycleSubmissionPriority,
    started: Option<Arc<tokio::sync::Notify>>,
    release: Option<Arc<tokio::sync::Notify>>,
    seen: Arc<Mutex<Vec<LifecycleSubmissionPriority>>>,
}

struct PanickingLifecycleSubmissionItem {
    request_id: String,
}

#[async_trait]
impl LifecycleSubmissionItem for PanickingLifecycleSubmissionItem {
    fn request_id(&self) -> &str {
        &self.request_id
    }

    fn priority(&self) -> LifecycleSubmissionPriority {
        LifecycleSubmissionPriority::Pending
    }

    async fn execute(self: Box<Self>, _admission: LifecycleAdmissionPermit) {
        panic!("forced lifecycle submission panic");
    }
}

struct PanickingTerminalExecutionItem {
    request_id: String,
}

#[async_trait]
impl super::terminal_worker::TerminalExecutionItem for PanickingTerminalExecutionItem {
    fn request_id(&self) -> &str {
        &self.request_id
    }

    async fn execute(self: Box<Self>) {
        panic!("forced terminal execution panic");
    }
}

struct CompletingTerminalExecutionItem {
    request_id: String,
    completion: tokio::sync::oneshot::Sender<()>,
}

#[async_trait]
impl super::terminal_worker::TerminalExecutionItem for CompletingTerminalExecutionItem {
    fn request_id(&self) -> &str {
        &self.request_id
    }

    async fn execute(self: Box<Self>) {
        let _ = self.completion.send(());
    }
}

struct PanickingFirstBytePersistenceItem {
    _marker_guard: super::first_byte::FirstByteMarkerGuard,
    record: UpsertUsageRecord,
}

#[async_trait]
impl super::first_byte::FirstBytePersistenceItem for PanickingFirstBytePersistenceItem {
    fn batch_identity(&self) -> Option<usize> {
        panic!("forced first-byte identity panic");
    }

    async fn is_current(&self) -> bool {
        true
    }

    fn build_record(&self) -> Result<UpsertUsageRecord, DataLayerError> {
        Ok(self.record.clone())
    }

    async fn write_batch(&self, _records: Vec<UpsertUsageRecord>) -> Result<(), DataLayerError> {
        unreachable!("identity panic should precede the write")
    }

    async fn complete_success(self: Box<Self>) {
        unreachable!("identity panic should precede completion")
    }

    async fn complete_cancelled(self: Box<Self>) {
        unreachable!("test item is always current")
    }

    async fn enqueue_fallback(self: Box<Self>) {
        unreachable!("identity panic should precede fallback")
    }
}

#[async_trait]
impl LifecycleSubmissionItem for TestLifecycleSubmissionItem {
    fn request_id(&self) -> &str {
        &self.request_id
    }

    fn priority(&self) -> LifecycleSubmissionPriority {
        self.priority
    }

    async fn execute(self: Box<Self>, _admission: LifecycleAdmissionPermit) {
        if let Some(started) = self.started {
            started.notify_one();
        }
        if let Some(release) = self.release {
            release.notified().await;
        }
        self.seen
            .lock()
            .expect("lifecycle test seen lock")
            .push(self.priority);
    }
}

#[derive(Default)]
struct NoRedisUsageStore {
    records: Mutex<Vec<UpsertUsageRecord>>,
    enrichment_failures: AtomicUsize,
    enrichment_calls: AtomicUsize,
    enriched_costs: Option<(f64, f64)>,
}

struct QueueConfiguredUsageStore {
    inner: NoRedisUsageStore,
    queue: Arc<dyn RuntimeQueueStore>,
}

#[derive(Clone)]
struct CloneQueueConfiguredUsageStore {
    records: Arc<Mutex<Vec<UpsertUsageRecord>>>,
    queue: Arc<dyn RuntimeQueueStore>,
}

#[derive(Clone)]
struct BatchingQueueUsageStore {
    records: Arc<Mutex<Vec<UpsertUsageRecord>>>,
    queue: Arc<dyn RuntimeQueueStore>,
}

#[derive(Clone)]
struct OrderedBatchUsageStore {
    records: Arc<Mutex<Vec<UpsertUsageRecord>>>,
    pending_batch_sizes: Arc<Mutex<Vec<usize>>>,
    pending_attempts: Arc<Mutex<BTreeMap<String, usize>>>,
    permanent_pending_failure_request_id: Option<Arc<str>>,
    remaining_pending_failures: Arc<AtomicUsize>,
    remaining_pending_panics: Arc<AtomicUsize>,
    remaining_first_byte_panics: Arc<AtomicUsize>,
    queue: Arc<dyn RuntimeQueueStore>,
}

#[derive(Clone)]
struct BlockingNonBatchPendingStore {
    release_writes: Arc<tokio::sync::Semaphore>,
    writes_in_flight: Arc<AtomicUsize>,
    max_writes_in_flight: Arc<AtomicUsize>,
    writes_completed: Arc<AtomicUsize>,
}

#[derive(Clone)]
struct AdmissionBlockedUsageStore {
    release_writes: Arc<tokio::sync::Semaphore>,
    writes_in_flight: Arc<AtomicUsize>,
    max_writes_in_flight: Arc<AtomicUsize>,
    writes_completed: Arc<AtomicUsize>,
}

struct BlockingNonBatchPendingItem {
    request_id: String,
    record: UpsertUsageRecord,
    store: BlockingNonBatchPendingStore,
    record_gate: Arc<super::UsageWorkerRecordConcurrencyGate>,
    completed: Arc<AtomicUsize>,
    degraded: Arc<AtomicUsize>,
}

struct PanicOnceQueueConfiguredUsageStore {
    inner: CloneQueueConfiguredUsageStore,
    remaining_panics: AtomicUsize,
}

#[derive(Clone)]
struct PanicOncePolicyQueueConfiguredUsageStore {
    inner: CloneQueueConfiguredUsageStore,
    remaining_policy_panics: Arc<AtomicUsize>,
    policy_reads: Arc<AtomicUsize>,
}

struct EnrichmentCountingQueueStore {
    records: Mutex<Vec<UpsertUsageRecord>>,
    queue: Arc<dyn RuntimeQueueStore>,
    enrich_calls: AtomicUsize,
}

#[derive(Clone)]
struct FailingWriteQueueConfiguredUsageStore {
    queue: Arc<dyn RuntimeQueueStore>,
    upsert_attempts: Arc<AtomicUsize>,
}

#[derive(Clone)]
struct QueueOnlyUsageStore {
    queue: Arc<dyn RuntimeQueueStore>,
    upsert_attempts: Arc<AtomicUsize>,
}

#[derive(Clone)]
struct BlockingWriteQueueConfiguredUsageStore {
    records: Arc<Mutex<Vec<UpsertUsageRecord>>>,
    queue: Arc<dyn RuntimeQueueStore>,
    write_started: Arc<tokio::sync::Notify>,
    release_writes: Arc<tokio::sync::Notify>,
    writes_completed: Arc<AtomicUsize>,
}

#[derive(Clone)]
struct BlockingPolicyQueueConfiguredUsageStore {
    queue: Arc<dyn RuntimeQueueStore>,
    policy_started: Arc<tokio::sync::Notify>,
    release_policy: Arc<tokio::sync::Notify>,
    policy_released: Arc<AtomicBool>,
    policy_reads: Arc<AtomicUsize>,
}

impl BlockingPolicyQueueConfiguredUsageStore {
    fn new(queue: Arc<dyn RuntimeQueueStore>) -> Self {
        Self {
            queue,
            policy_started: Arc::new(tokio::sync::Notify::new()),
            release_policy: Arc::new(tokio::sync::Notify::new()),
            policy_released: Arc::new(AtomicBool::new(false)),
            policy_reads: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn release_blocked_policy(&self) {
        self.policy_released.store(true, Ordering::Release);
        self.release_policy.notify_waiters();
    }
}

#[derive(Default)]
struct FailingPolicyUsageStore {
    inner: NoRedisUsageStore,
    policy_reads: AtomicUsize,
}

struct FlakyAppendQueueStore {
    inner: Arc<dyn RuntimeQueueStore>,
    remaining_failures: AtomicUsize,
    append_attempts: AtomicUsize,
    successful_appends: AtomicUsize,
    active_appends: AtomicUsize,
    max_active_appends: AtomicUsize,
    append_delay_ms: u64,
}

impl FlakyAppendQueueStore {
    fn new(inner: Arc<dyn RuntimeQueueStore>, remaining_failures: usize) -> Self {
        Self {
            inner,
            remaining_failures: AtomicUsize::new(remaining_failures),
            append_attempts: AtomicUsize::new(0),
            successful_appends: AtomicUsize::new(0),
            active_appends: AtomicUsize::new(0),
            max_active_appends: AtomicUsize::new(0),
            append_delay_ms: 0,
        }
    }

    fn with_append_delay_ms(mut self, append_delay_ms: u64) -> Self {
        self.append_delay_ms = append_delay_ms;
        self
    }
}

async fn wait_for_enqueue_dispatcher_to_drain(runtime: &UsageRuntime, expected_recovered: u64) {
    timeout(Duration::from_secs(5), async {
        loop {
            let snapshot = runtime.metrics_snapshot();
            if snapshot.enqueue_retry_recovered_total >= expected_recovered
                && snapshot.enqueue_retry_pending == 0
            {
                return;
            }
            sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("local usage enqueue dispatcher should drain");
}
