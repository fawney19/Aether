use super::*;
use aether_contracts::RequestBody;
use aether_data_contracts::repository::candidates::RequestCandidateReadRepository;
use aether_data_contracts::repository::usage::{
    StoredRequestUsageAudit, UsageBodyCaptureState, UsageReadRepository, UsageWriteRepository,
};
use aether_data_runtime::repository::candidates::InMemoryRequestCandidateRepository;
use aether_data_runtime::repository::usage::InMemoryUsageReadRepository;
use aether_usage_runtime::{
    build_lifecycle_usage_seed, build_pending_usage_record, UsageRuntimeConfig,
};
use std::collections::BTreeMap;
use std::time::Duration;

use crate::dispatch::candidates::runtime::{
    ensure_execution_request_candidate_slot, snapshot_local_request_candidate_status,
};

const TEST_ERROR_TYPE: &str = "local_stream_attempt_cancelled";
const TEST_ERROR_MESSAGE: &str = "Local stream attempt was dropped before terminal finalization.";

fn test_stream_plan(request_id: &str) -> ExecutionPlan {
    ExecutionPlan {
        target: Default::default(),
        request_id: request_id.to_string(),
        candidate_id: None,
        provider_name: Some("Anthropic".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://example.test/v1/messages".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"stream": true, "service_tier": "priority"})),
        stream: true,
        client_api_format: "claude:messages".to_string(),
        provider_api_format: "claude:messages".to_string(),
        model_name: Some("claude-sonnet-4-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    }
}

fn test_report_context() -> Option<Value> {
    Some(json!({
        "candidate_index": 0,
        "retry_index": 0,
        "user_id": "user-cancel",
        "api_key_id": "api-key-cancel",
        "client_api_format": "claude:messages",
        "provider_api_format": "claude:messages",
        "request_path": "/v1/messages",
        "request_path_and_query": "/v1/messages?beta=true",
        "upstream_url": "https://example.test/v1/messages",
        "mapped_model": "claude-sonnet-4-5",
        "original_request_body": {"stream": true, "messages": []},
    }))
}

fn test_state(
    usage_repository: &Arc<InMemoryUsageReadRepository>,
    request_candidate_repository: &Arc<InMemoryRequestCandidateRepository>,
) -> AppState {
    AppState::new()
        .expect("gateway state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_request_candidate_and_usage_repository_for_tests(
                Arc::clone(request_candidate_repository),
                Arc::clone(usage_repository),
            ),
        )
        .with_usage_runtime_for_tests(UsageRuntimeConfig {
            enabled: true,
            ..UsageRuntimeConfig::default()
        })
}

/// Writes the `pending` rows the same way a stream attempt does before it
/// dispatches to the provider, and returns the candidate slot snapshot the
/// attempt owns from that point on.
async fn record_pending_attempt(
    state: &AppState,
    plan: &mut ExecutionPlan,
    report_context: &mut Option<Value>,
    candidate_started_unix_ms: u64,
) -> LocalRequestCandidateStatusSnapshot {
    ensure_execution_request_candidate_slot(state, plan, report_context).await;
    state.usage_runtime.record_pending(
        state.usage_lifecycle_data_state().as_ref(),
        build_lifecycle_usage_seed(plan, report_context.as_ref()),
    );
    let snapshot = snapshot_local_request_candidate_status(plan, report_context.as_ref())
        .expect("attempt should own a candidate slot");
    record_local_request_candidate_status_snapshot(
        state,
        &snapshot,
        SchedulerRequestCandidateStatusUpdate {
            status: RequestCandidateStatus::Pending,
            status_code: None,
            error_type: None,
            error_message: None,
            latency_ms: None,
            started_at_unix_ms: Some(candidate_started_unix_ms),
            finished_at_unix_ms: None,
        },
    )
    .await;
    snapshot
}

async fn wait_for_usage_status(
    usage_repository: &InMemoryUsageReadRepository,
    request_id: &str,
    status: &str,
) -> Option<StoredRequestUsageAudit> {
    for _ in 0..50 {
        if let Some(usage) = usage_repository
            .find_by_request_id(request_id)
            .await
            .expect("usage should read")
        {
            if usage.status == status {
                return Some(usage);
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    None
}

#[tokio::test]
async fn armed_guard_settles_a_dropped_attempt_as_cancelled() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = test_state(&usage_repository, &request_candidate_repository);
    let mut plan = test_stream_plan("stream-cancel-guard-request");
    let mut report_context = test_report_context();
    let candidate_started_unix_ms = current_request_candidate_unix_ms();
    let snapshot = record_pending_attempt(
        &state,
        &mut plan,
        &mut report_context,
        candidate_started_unix_ms,
    )
    .await;

    {
        let mut guard =
            AttemptCancellationGuard::disarmed(&state, TEST_ERROR_TYPE, TEST_ERROR_MESSAGE);
        guard.arm(
            &plan,
            report_context.as_ref(),
            Some(&snapshot),
            candidate_started_unix_ms,
            Instant::now(),
        );
    }

    let usage = wait_for_usage_status(
        usage_repository.as_ref(),
        "stream-cancel-guard-request",
        "cancelled",
    )
    .await
    .expect("cancelled usage should be recorded");
    assert_eq!(usage.billing_status, "void");
    assert_eq!(usage.status_code, Some(CLIENT_CANCELLED_STATUS_CODE));
    assert_eq!(usage.error_category.as_deref(), Some("cancelled"));
    assert!(usage.response_time_ms.is_some());

    let candidates = request_candidate_repository
        .list_by_request_id("stream-cancel-guard-request")
        .await
        .expect("candidates should read");
    let candidate = candidates.first().expect("candidate row should exist");
    assert_eq!(candidate.status, RequestCandidateStatus::Cancelled);
    assert_eq!(candidate.status_code, Some(CLIENT_CANCELLED_STATUS_CODE));
    assert_eq!(candidate.error_type.as_deref(), Some(TEST_ERROR_TYPE));
    assert!(candidate.finished_at_unix_ms.is_some());
}

#[tokio::test]
async fn settling_a_dropped_attempt_respects_disabled_request_body_capture() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = test_state(&usage_repository, &request_candidate_repository);
    let mut plan = test_stream_plan("stream-cancel-guard-capture");
    let mut report_context = test_report_context();
    let candidate_started_unix_ms = current_request_candidate_unix_ms();
    let snapshot = record_pending_attempt(
        &state,
        &mut plan,
        &mut report_context,
        candidate_started_unix_ms,
    )
    .await;
    let captured_body = json!({"stream": true, "service_tier": "priority"});
    let mut capture = build_pending_usage_record(
        &plan,
        report_context.as_ref(),
        current_request_candidate_unix_ms() / 1_000,
    )
    .expect("pending usage record should build");
    capture.provider_request_body = Some(captured_body.clone());
    capture.provider_request_body_state = Some(UsageBodyCaptureState::Inline);
    usage_repository
        .upsert(capture)
        .await
        .expect("captured request body should upsert");

    {
        let mut guard =
            AttemptCancellationGuard::disarmed(&state, TEST_ERROR_TYPE, TEST_ERROR_MESSAGE);
        guard.arm(
            &plan,
            report_context.as_ref(),
            Some(&snapshot),
            candidate_started_unix_ms,
            Instant::now(),
        );
    }

    let usage = wait_for_usage_status(
        usage_repository.as_ref(),
        "stream-cancel-guard-capture",
        "cancelled",
    )
    .await
    .expect("cancelled usage should be recorded");
    assert_eq!(usage.provider_request_body, None);
    assert_eq!(usage.provider_request_body_ref, None);
    assert_eq!(
        usage.provider_request_body_state,
        Some(UsageBodyCaptureState::Disabled)
    );
}

#[tokio::test]
async fn guard_stands_down_when_the_watchdog_abandons_the_attempt() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = test_state(&usage_repository, &request_candidate_repository);
    let mut plan = test_stream_plan("stream-watchdog-guard-request");
    let mut report_context = test_report_context();
    let candidate_started_unix_ms = current_request_candidate_unix_ms();
    let snapshot = record_pending_attempt(
        &state,
        &mut plan,
        &mut report_context,
        candidate_started_unix_ms,
    )
    .await;

    let watchdog = StreamCandidateWatchdogProgress::shared();
    Arc::clone(&watchdog)
        .scope(async {
            let mut guard =
                AttemptCancellationGuard::disarmed(&state, TEST_ERROR_TYPE, TEST_ERROR_MESSAGE);
            guard.arm(
                &plan,
                report_context.as_ref(),
                Some(&snapshot),
                candidate_started_unix_ms,
                Instant::now(),
            );
            // The watchdog gives up and takes over settlement before the
            // abandoned attempt is dropped.
            watchdog.mark_abandoned();
        })
        .await;

    assert!(wait_for_usage_status(
        usage_repository.as_ref(),
        "stream-watchdog-guard-request",
        "cancelled",
    )
    .await
    .is_none());
}

#[tokio::test]
async fn disarmed_guard_leaves_the_attempt_pending() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = test_state(&usage_repository, &request_candidate_repository);
    let mut plan = test_stream_plan("stream-disarmed-guard-request");
    let mut report_context = test_report_context();
    let candidate_started_unix_ms = current_request_candidate_unix_ms();
    let snapshot = record_pending_attempt(
        &state,
        &mut plan,
        &mut report_context,
        candidate_started_unix_ms,
    )
    .await;

    {
        let mut guard =
            AttemptCancellationGuard::disarmed(&state, TEST_ERROR_TYPE, TEST_ERROR_MESSAGE);
        guard.arm(
            &plan,
            report_context.as_ref(),
            Some(&snapshot),
            candidate_started_unix_ms,
            Instant::now(),
        );
        guard.disarm();
    }

    assert!(wait_for_usage_status(
        usage_repository.as_ref(),
        "stream-disarmed-guard-request",
        "cancelled",
    )
    .await
    .is_none());
}
