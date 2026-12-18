use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use aether_contracts::{ExecutionPlan, RequestBody};
use aether_data_contracts::repository::candidates::{
    RequestCandidateReadRepository, RequestCandidateStatus, StoredRequestCandidate,
    UpsertRequestCandidateRecord,
};
use aether_data_runtime::repository::auth::{
    InMemoryAuthApiKeySnapshotRepository, StoredAuthApiKeyExportRecord,
};
use aether_data_runtime::repository::candidates::InMemoryRequestCandidateRepository;
use aether_data_runtime::repository::usage::InMemoryUsageReadRepository;
use aether_scheduling_selection::SchedulerMinimalCandidateSelectionCandidate;
use serde_json::json;

use super::capabilities::select_requested_model_capabilities;
use super::{
    ensure_execution_request_candidate_slot, persist_available_local_candidate,
    record_report_request_candidate_status, resolve_request_candidate_required_capabilities,
    snapshot_local_request_candidate_status, try_enqueue_local_request_candidate_status_snapshot,
    RequestCandidateRuntimeWriter,
};
use crate::data::GatewayDataState;
use crate::AppState;
use aether_scheduling_selection::SchedulerRequestCandidateStatusUpdate;

fn build_test_state(repository: Arc<InMemoryRequestCandidateRepository>) -> AppState {
    AppState::new()
        .expect("gateway state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_request_candidate_and_usage_repository_for_tests(
                repository,
                Arc::new(InMemoryUsageReadRepository::default()),
            ),
        )
}

fn build_test_state_with_auth(
    repository: Arc<InMemoryRequestCandidateRepository>,
    auth_repository: Arc<InMemoryAuthApiKeySnapshotRepository>,
) -> AppState {
    AppState::new()
        .expect("gateway state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_request_candidate_and_usage_repository_for_tests(
                repository,
                Arc::new(InMemoryUsageReadRepository::default()),
            )
            .with_auth_api_key_reader(auth_repository),
        )
}

#[derive(Default)]
struct SynchronousStatusWriter {
    records: Mutex<Vec<UpsertRequestCandidateRecord>>,
}

#[async_trait::async_trait]
impl RequestCandidateRuntimeWriter for SynchronousStatusWriter {
    fn has_request_candidate_data_writer(&self) -> bool {
        true
    }

    async fn upsert_request_candidate(
        &self,
        _candidate: UpsertRequestCandidateRecord,
    ) -> Result<Option<StoredRequestCandidate>, crate::GatewayError> {
        panic!("synchronous status fast path must not call the async writer")
    }

    fn try_enqueue_request_candidate_status(
        &self,
        candidate: UpsertRequestCandidateRecord,
    ) -> Result<(), UpsertRequestCandidateRecord> {
        self.records
            .lock()
            .expect("synchronous status records lock")
            .push(candidate);
        Ok(())
    }
}

fn sample_plan() -> ExecutionPlan {
    ExecutionPlan {
        target: Default::default(),
        request_id: "req-request-candidate-seed-123".to_string(),
        candidate_id: None,
        provider_name: Some("openai".to_string()),
        provider_id: "provider-request-candidate-seed-123".to_string(),
        endpoint_id: "endpoint-request-candidate-seed-123".to_string(),
        key_id: "key-request-candidate-seed-123".to_string(),
        method: "POST".to_string(),
        url: "https://api.openai.example/v1/chat/completions".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"model": "gpt-5", "messages": []})),
        stream: false,
        client_api_format: "openai:chat".to_string(),
        provider_api_format: "openai:chat".to_string(),
        model_name: Some("gpt-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    }
}

#[test]
fn streaming_snapshot_uses_synchronous_status_enqueue_fast_path() {
    let mut plan = sample_plan();
    plan.candidate_id = Some("candidate-streaming-fast-path".to_string());
    let snapshot = snapshot_local_request_candidate_status(&plan, None)
        .expect("candidate snapshot should build");
    let writer = SynchronousStatusWriter::default();

    try_enqueue_local_request_candidate_status_snapshot(
        &writer,
        &snapshot,
        SchedulerRequestCandidateStatusUpdate {
            status: RequestCandidateStatus::Streaming,
            status_code: Some(200),
            error_type: None,
            error_message: None,
            latency_ms: None,
            started_at_unix_ms: Some(123),
            finished_at_unix_ms: None,
        },
    )
    .expect("streaming status should use the synchronous enqueue path");

    let records = writer
        .records
        .lock()
        .expect("synchronous status records lock");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].status, RequestCandidateStatus::Streaming);
    assert_eq!(records[0].status_code, Some(200));
}

#[test]
fn saturated_provider_key_snapshot_persists_capacity_skip_reason() {
    let mut plan = sample_plan();
    plan.candidate_id = Some("candidate-provider-key-saturated".to_string());
    let snapshot = snapshot_local_request_candidate_status(&plan, None)
        .expect("candidate snapshot should build");
    let writer = SynchronousStatusWriter::default();

    try_enqueue_local_request_candidate_status_snapshot(
        &writer,
        &snapshot,
        SchedulerRequestCandidateStatusUpdate {
            status: RequestCandidateStatus::Skipped,
            status_code: Some(429),
            error_type: Some("provider_key_concurrency_limit_reached".to_string()),
            error_message: Some("provider key concurrency limit reached: 1".to_string()),
            latency_ms: Some(0),
            started_at_unix_ms: Some(123),
            finished_at_unix_ms: Some(123),
        },
    )
    .expect("saturated status should use the synchronous enqueue path");

    let records = writer
        .records
        .lock()
        .expect("synchronous status records lock");
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0].skip_reason.as_deref(),
        Some("provider_key_concurrency_limit_reached")
    );
}

fn sample_minimal_candidate() -> SchedulerMinimalCandidateSelectionCandidate {
    SchedulerMinimalCandidateSelectionCandidate {
        provider_id: "provider-1".to_string(),
        provider_name: "Provider".to_string(),
        provider_type: "custom".to_string(),
        provider_priority: 0,
        endpoint_id: "endpoint-1".to_string(),
        endpoint_api_format: "openai:chat".to_string(),
        key_id: "provider-key-1".to_string(),
        key_name: "provider-key-1".to_string(),
        key_auth_type: "api_key".to_string(),
        key_internal_priority: 0,
        key_global_priority_for_format: Some(0),
        key_capabilities: Some(json!({"provider_only_capability": true})),
        model_id: "model-1".to_string(),
        global_model_id: "global-model-1".to_string(),
        global_model_name: "gpt-5".to_string(),
        selected_provider_model_name: "gpt-5".to_string(),
        supports_streaming: true,
        mapping_matched_model: None,
    }
}

#[tokio::test]
async fn seeds_execution_request_candidate_slot_for_plan_without_candidate_id() {
    let repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = build_test_state(Arc::clone(&repository));
    let mut plan = sample_plan();
    let mut report_context = Some(json!({
        "request_id": "req-request-candidate-seed-123",
        "client_api_format": "openai:chat"
    }));

    ensure_execution_request_candidate_slot(&state, &mut plan, &mut report_context).await;

    let candidate_id = plan
        .candidate_id
        .clone()
        .expect("candidate id should be seeded");
    let report_context = report_context.expect("report context should be populated");
    assert_eq!(
        report_context
            .get("candidate_id")
            .and_then(|value| value.as_str()),
        Some(candidate_id.as_str())
    );
    assert_eq!(
        report_context
            .get("candidate_index")
            .and_then(|value| value.as_u64()),
        Some(0)
    );
    assert_eq!(
        report_context
            .get("provider_id")
            .and_then(|value| value.as_str()),
        Some("provider-request-candidate-seed-123")
    );

    let stored = repository
        .list_by_request_id("req-request-candidate-seed-123")
        .await
        .expect("request candidates should read");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].id, candidate_id);
    assert_eq!(stored[0].status, RequestCandidateStatus::Pending);
    assert_eq!(
        stored[0].provider_id.as_deref(),
        Some("provider-request-candidate-seed-123")
    );
    assert_eq!(
        stored[0].endpoint_id.as_deref(),
        Some("endpoint-request-candidate-seed-123")
    );
    assert_eq!(
        stored[0].key_id.as_deref(),
        Some("key-request-candidate-seed-123")
    );
}

#[tokio::test]
async fn does_not_reseed_execution_request_candidate_slot_when_report_context_matches_plan_candidate_id(
) {
    let repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = build_test_state(Arc::clone(&repository));
    let mut plan = sample_plan();
    plan.candidate_id = Some("cand-existing-123".to_string());
    let mut report_context = Some(json!({
        "request_id": "req-request-candidate-seed-123",
        "candidate_id": "cand-existing-123"
    }));

    ensure_execution_request_candidate_slot(&state, &mut plan, &mut report_context).await;

    assert_eq!(plan.candidate_id.as_deref(), Some("cand-existing-123"));
    let stored = repository
        .list_by_request_id("req-request-candidate-seed-123")
        .await
        .expect("request candidates should read");
    assert!(stored.is_empty());
    assert_eq!(
        report_context
            .as_ref()
            .and_then(|value| value.get("candidate_id"))
            .and_then(|value| value.as_str()),
        Some("cand-existing-123")
    );
}

#[tokio::test]
async fn seeds_execution_request_candidate_slot_when_plan_candidate_id_lacks_report_context() {
    let repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = build_test_state(Arc::clone(&repository));
    let mut plan = sample_plan();
    plan.candidate_id = Some("cand-existing-123".to_string());
    let mut report_context = None;

    ensure_execution_request_candidate_slot(&state, &mut plan, &mut report_context).await;

    assert_eq!(plan.candidate_id.as_deref(), Some("cand-existing-123"));
    let report_context = report_context.expect("report context should be populated");
    assert_eq!(
        report_context
            .get("candidate_id")
            .and_then(|value| value.as_str()),
        Some("cand-existing-123")
    );
    let stored = repository
        .list_by_request_id("req-request-candidate-seed-123")
        .await
        .expect("request candidates should read");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].id, "cand-existing-123");
    assert_eq!(stored[0].status, RequestCandidateStatus::Pending);
}

#[tokio::test]
async fn records_report_request_candidate_status_for_existing_slot() {
    let repository = Arc::new(InMemoryRequestCandidateRepository::seed(vec![
        StoredRequestCandidate::new(
            "cand-report-123".to_string(),
            "req-report-123".to_string(),
            Some("user-1".to_string()),
            Some("api-key-1".to_string()),
            None,
            None,
            0,
            0,
            Some("provider-report-123".to_string()),
            Some("endpoint-report-123".to_string()),
            Some("key-report-123".to_string()),
            RequestCandidateStatus::Pending,
            None,
            false,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            100_000,
            Some(100_000),
            None,
        )
        .expect("request candidate should build"),
    ]));
    let state = build_test_state(Arc::clone(&repository));
    let report_context = json!({
        "request_id": "req-report-123",
        "candidate_id": "cand-report-123",
        "candidate_index": 0,
        "retry_index": 0,
        "provider_id": "provider-report-123",
        "endpoint_id": "endpoint-report-123",
        "key_id": "key-report-123"
    });

    record_report_request_candidate_status(
        &state,
        Some(&report_context),
        SchedulerRequestCandidateStatusUpdate {
            status: RequestCandidateStatus::Success,
            status_code: Some(200),
            error_type: None,
            error_message: None,
            latency_ms: Some(25),
            started_at_unix_ms: Some(101),
            finished_at_unix_ms: Some(102),
        },
    )
    .await;

    let stored = repository
        .list_by_request_id("req-report-123")
        .await
        .expect("request candidates should read");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].id, "cand-report-123");
    assert_eq!(stored[0].status, RequestCandidateStatus::Success);
    assert_eq!(stored[0].status_code, Some(200));
    assert_eq!(stored[0].latency_ms, Some(25));
    // Report updates preserve the original attempt start timestamp from
    // the persisted slot; the update's value is only used when no start
    // timestamp has been recorded yet.
    assert_eq!(stored[0].started_at_unix_ms, Some(100_000));
    assert_eq!(stored[0].finished_at_unix_ms, Some(102));
}

#[tokio::test]
async fn resolves_request_candidate_required_capabilities_from_user_model_and_api_key() {
    let repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let auth_repository = Arc::new(
        InMemoryAuthApiKeySnapshotRepository::default().with_export_records(vec![
            StoredAuthApiKeyExportRecord::new(
                "user-1".to_string(),
                "api-key-1".to_string(),
                "hash-1".to_string(),
                None,
                Some("default".to_string()),
                None,
                None,
                None,
                None,
                None,
                Some(json!({"cache_1h": false, "context_1m": true})),
                true,
                None,
                false,
                0,
                0,
                0.0,
                false,
            )
            .expect("export record should build"),
        ]),
    );
    let state = build_test_state_with_auth(repository, auth_repository)
        .with_auth_user_model_capability_settings_for_tests(
            "user-1",
            json!({
                "gpt-5": {
                    "cache_1h": true,
                    "context_1m": false
                }
            }),
        );
    let explicit_required_capabilities = json!({"gemini_files": true});

    let required_capabilities = resolve_request_candidate_required_capabilities(
        &state,
        "user-1",
        "api-key-1",
        Some("gpt-5"),
        Some(&explicit_required_capabilities),
        None,
    )
    .await
    .expect("required capabilities should resolve");

    assert_eq!(required_capabilities["cache_1h"], json!(false));
    assert_eq!(required_capabilities["context_1m"], json!(true));
    assert_eq!(required_capabilities["gemini_files"], json!(true));
}

#[test]
fn requested_model_capabilities_use_the_policy_resolved_base_model() {
    let base_only = json!({
        "deployment-alias": {
            "context_1m": true
        }
    });
    assert_eq!(
        select_requested_model_capabilities(
            Some(&base_only),
            Some("deployment-alias-VendorFuture"),
            Some("deployment-alias"),
        ),
        Some(&base_only["deployment-alias"])
    );
    assert_eq!(
        select_requested_model_capabilities(
            Some(&base_only),
            Some("deployment-alias-VendorFuture"),
            None,
        ),
        None
    );

    let exact_and_base = json!({
        "deployment-alias-VendorFuture": {
            "cache_1h": true
        },
        "deployment-alias": {
            "context_1m": true
        }
    });
    assert_eq!(
        select_requested_model_capabilities(
            Some(&exact_and_base),
            Some("deployment-alias-VendorFuture"),
            Some("deployment-alias"),
        ),
        Some(&exact_and_base["deployment-alias-VendorFuture"])
    );
}

#[tokio::test]
async fn persists_request_required_capabilities_instead_of_provider_key_capabilities() {
    let repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = build_test_state(Arc::clone(&repository));
    let required_capabilities = json!({"cache_1h": true});

    persist_available_local_candidate(
        &state,
        "req-runtime-cap-123",
        "user-1",
        "api-key-1",
        &sample_minimal_candidate(),
        0,
        0,
        "cand-runtime-cap-123",
        Some(&required_capabilities),
        None,
        100_000,
        "request candidate persist should succeed",
    )
    .await;

    let stored = repository
        .list_by_request_id("req-runtime-cap-123")
        .await
        .expect("request candidates should read");
    assert_eq!(stored.len(), 1);
    assert_eq!(
        stored[0].required_capabilities,
        Some(required_capabilities.clone())
    );
    assert_ne!(
        stored[0].required_capabilities,
        sample_minimal_candidate().key_capabilities
    );
}
