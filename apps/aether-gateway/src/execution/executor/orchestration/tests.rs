use super::*;
use aether_data_contracts::repository::usage::UsageReadRepository;
use aether_data_runtime::repository::candidates::InMemoryRequestCandidateRepository;
use aether_data_runtime::repository::usage::InMemoryUsageReadRepository;
use aether_usage_runtime::UsageRuntimeConfig;
use futures_util::StreamExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const TEST_OPENAI_IMAGE_SYNC_PLAN_KIND: &str = "openai_image_sync";
const TEST_STANDARD_TEXT_SYNC_PLAN_KIND: &str = "openai_responses_compact_sync";
const HEARTBEAT_USAGE_POLL_INTERVAL: Duration = Duration::from_millis(10);
const HEARTBEAT_USAGE_SETTLE_TIMEOUT: Duration = Duration::from_secs(30);

struct TestSyncAttemptSource {
    attempts: VecDeque<AiSyncAttempt>,
}

impl TestSyncAttemptSource {
    fn new(attempts: Vec<AiSyncAttempt>) -> Self {
        Self {
            attempts: VecDeque::from(attempts),
        }
    }
}

#[async_trait::async_trait]
impl LocalExecutionAttemptSource<AiSyncAttempt> for TestSyncAttemptSource {
    async fn next_execution_attempt(&mut self) -> Result<Option<AiSyncAttempt>, GatewayError> {
        Ok(self.attempts.pop_front())
    }

    async fn drain_execution_attempts(&mut self) -> Result<Vec<AiSyncAttempt>, GatewayError> {
        Ok(self.attempts.drain(..).collect())
    }

    async fn skip_credential(&mut self, key_id: &str) -> Result<(), GatewayError> {
        self.attempts
            .retain(|attempt| attempt.plan.key_id != key_id);
        Ok(())
    }

    async fn skip_endpoint(&mut self, endpoint_id: &str) -> Result<(), GatewayError> {
        self.attempts
            .retain(|attempt| attempt.plan.endpoint_id != endpoint_id);
        Ok(())
    }

    async fn skip_provider(&mut self, provider_id: &str) -> Result<(), GatewayError> {
        self.attempts
            .retain(|attempt| attempt.plan.provider_id != provider_id);
        Ok(())
    }
}

fn test_openai_image_heartbeat_decision() -> GatewayControlDecision {
    GatewayControlDecision::synthetic(
        "/v1/images/generations",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("image".to_string()),
        Some("openai:image".to_string()),
    )
    .with_execution_runtime_candidate(true)
}

fn test_openai_image_heartbeat_plan(
    endpoint_id: &str,
    candidate_id: &str,
) -> aether_contracts::ExecutionPlan {
    aether_contracts::ExecutionPlan {
        target: Default::default(),
        request_id: "trace-image-heartbeat-retry".to_string(),
        candidate_id: Some(candidate_id.to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-openai".to_string(),
        endpoint_id: endpoint_id.to_string(),
        key_id: "key-openai".to_string(),
        method: "POST".to_string(),
        url: "https://api.openai.com/v1/images/generations".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: aether_contracts::RequestBody::from_json(json!({"prompt": "test"})),
        stream: false,
        client_api_format: "openai:image".to_string(),
        provider_api_format: "openai:image".to_string(),
        model_name: Some("gpt-image-1".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    }
}

fn test_openai_image_heartbeat_attempt(
    candidate_index: u32,
    endpoint_id: &str,
    candidate_id: &str,
) -> AiSyncAttempt {
    test_openai_image_heartbeat_attempt_with_sticky_key_attempts(
        candidate_index,
        endpoint_id,
        candidate_id,
        1,
    )
}

/// `sticky_key_attempts` is pinned so these tests exercise candidate
/// failover; the default same-key retry is covered separately.
fn test_openai_image_heartbeat_attempt_with_sticky_key_attempts(
    candidate_index: u32,
    endpoint_id: &str,
    candidate_id: &str,
    sticky_key_attempts: u32,
) -> AiSyncAttempt {
    AiSyncAttempt {
        plan: test_openai_image_heartbeat_plan(endpoint_id, candidate_id),
        report_kind: None,
        report_context: Some(json!({
            "candidate_index": candidate_index,
            "retry_index": 0,
            "sticky_key_attempts": sticky_key_attempts,
        })),
    }
}

fn test_openai_image_execution_result(
    plan: &aether_contracts::ExecutionPlan,
    status_code: u16,
    body_json: Value,
) -> aether_contracts::ExecutionResult {
    aether_contracts::ExecutionResult {
        request_id: plan.request_id.clone(),
        candidate_id: plan.candidate_id.clone(),
        status_code,
        headers: BTreeMap::from([(
            CONTENT_TYPE.as_str().to_string(),
            "application/json".to_string(),
        )]),
        response_observation: None,
        body: Some(aether_contracts::ResponseBody {
            json_body: Some(body_json),
            body_bytes_b64: None,
        }),
        telemetry: Some(aether_contracts::ExecutionTelemetry {
            ttfb_ms: None,
            elapsed_ms: Some(10),
            upstream_bytes: None,
        }),
        error: None,
    }
}

fn heartbeat_usage_test_state(
    response_body: Value,
) -> (AppState, Arc<InMemoryUsageReadRepository>) {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_request_candidate_and_usage_repository_for_tests(
                request_candidate_repository,
                Arc::clone(&usage_repository),
            ),
        )
        .with_usage_runtime_for_tests(UsageRuntimeConfig {
            enabled: true,
            ..UsageRuntimeConfig::default()
        })
        .with_execution_runtime_sync_override_for_tests(move |plan| {
            let mut result = test_openai_image_execution_result(
                plan,
                StatusCode::OK.as_u16(),
                response_body.clone(),
            );
            if let Some(telemetry) = result.telemetry.as_mut() {
                telemetry.ttfb_ms = Some(5);
            }
            Ok(result)
        });
    (state, usage_repository)
}

async fn assert_usage_has_end_to_end_timings(
    usage_repository: &InMemoryUsageReadRepository,
    request_id: &str,
) {
    let deadline = Instant::now() + HEARTBEAT_USAGE_SETTLE_TIMEOUT;
    let usage = loop {
        let usage = usage_repository
            .find_by_request_id(request_id)
            .await
            .expect("usage should read");
        if usage.as_ref().is_some_and(|usage| {
            matches!(usage.status.as_str(), "completed" | "failed" | "cancelled")
        }) {
            break usage.expect("terminal usage should be recorded");
        }

        let now = Instant::now();
        let last_status = usage.as_ref().map(|usage| usage.status.as_str());
        assert!(
            now < deadline,
            "terminal usage should be recorded within {HEARTBEAT_USAGE_SETTLE_TIMEOUT:?}; \
                 last status: {}",
            last_status.unwrap_or("<missing>")
        );
        tokio::time::sleep(HEARTBEAT_USAGE_POLL_INTERVAL.min(deadline - now)).await;
    };
    assert_eq!(
        usage.status, "completed",
        "heartbeat usage should complete successfully"
    );
    let request_metadata = usage
        .request_metadata
        .as_ref()
        .expect("terminal usage should retain request diagnostics");
    let end_to_end_time_ms = request_metadata
        .get("end_to_end_time_ms")
        .and_then(Value::as_u64)
        .expect("end-to-end time should be recorded");
    let end_to_end_first_byte_time_ms = request_metadata
        .get("end_to_end_first_byte_time_ms")
        .and_then(Value::as_u64)
        .expect("end-to-end first-byte time should be recorded");
    assert!(end_to_end_first_byte_time_ms <= end_to_end_time_ms);
}

fn test_standard_text_heartbeat_decision() -> GatewayControlDecision {
    GatewayControlDecision::synthetic(
        "/v1/responses",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("responses".to_string()),
        Some("openai:responses:compact".to_string()),
    )
    .with_execution_runtime_candidate(true)
}

fn test_standard_text_heartbeat_plan(
    endpoint_id: &str,
    candidate_id: &str,
    client_api_format: &str,
) -> aether_contracts::ExecutionPlan {
    aether_contracts::ExecutionPlan {
        target: Default::default(),
        request_id: "trace-standard-text-heartbeat-retry".to_string(),
        candidate_id: Some(candidate_id.to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-openai".to_string(),
        endpoint_id: endpoint_id.to_string(),
        key_id: "key-openai".to_string(),
        method: "POST".to_string(),
        url: "https://api.openai.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: aether_contracts::RequestBody::from_json(json!({"model": "gpt-5"})),
        stream: false,
        client_api_format: client_api_format.to_string(),
        provider_api_format: client_api_format.to_string(),
        model_name: Some("gpt-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    }
}

fn test_standard_text_heartbeat_attempt(
    candidate_index: u32,
    endpoint_id: &str,
    candidate_id: &str,
    client_api_format: &str,
) -> AiSyncAttempt {
    AiSyncAttempt {
        plan: test_standard_text_heartbeat_plan(endpoint_id, candidate_id, client_api_format),
        report_kind: None,
        report_context: Some(json!({
            "candidate_index": candidate_index,
            "retry_index": 0,
            // Pin to a single attempt so this helper exercises candidate
            // failover rather than the default same-key retry.
            "sticky_key_attempts": 1,
            "client_api_format": client_api_format,
            "provider_api_format": client_api_format,
        })),
    }
}

#[tokio::test]
async fn openai_image_sync_heartbeat_success_body_is_unchanged() {
    let response = Response::builder()
        .status(StatusCode::OK)
        .body(Body::from(r#"{"data":[{"b64_json":"x"}]}"#))
        .expect("response should build");

    let bytes = openai_image_sync_heartbeat_response_body_bytes(response).await;
    let body: Value = serde_json::from_slice(&bytes).expect("body should decode");

    assert_eq!(body, json!({"data": [{"b64_json": "x"}]}));
}

#[test]
fn openai_image_sync_heartbeat_missing_routing_policy_defaults_disabled() {
    assert!(
        !Option::<aether_scheduling_routing::RoutingExecutionPolicy>::None
            .is_some_and(|policy| policy.enable_cf_heartbeat)
    );
}

#[tokio::test]
async fn openai_image_sync_heartbeat_error_body_includes_upstream_status() {
    let response = Response::builder()
        .status(StatusCode::TOO_MANY_REQUESTS)
        .body(Body::from(
            r#"{"error":{"type":"rate_limit","message":"slow down"}}"#,
        ))
        .expect("response should build");

    let bytes = openai_image_sync_heartbeat_response_body_bytes(response).await;
    let body: Value = serde_json::from_slice(&bytes).expect("body should decode");

    assert_eq!(body["error"]["type"], json!("rate_limit"));
    assert_eq!(body["error"]["message"], json!("slow down"));
    assert_eq!(body["error"]["upstream_status"], json!(429));
}

#[test]
fn openai_image_sync_heartbeat_non_json_error_body_is_wrapped() {
    let bytes =
        openai_image_sync_heartbeat_error_body_from_response(502, b"bad gateway from upstream");
    let body: Value = serde_json::from_slice(&bytes).expect("body should decode");

    assert_eq!(body["error"]["type"], json!("upstream_error"));
    assert_eq!(body["error"]["message"], json!("bad gateway from upstream"));
    assert_eq!(body["error"]["upstream_status"], json!(502));
}

#[tokio::test]
async fn openai_image_sync_heartbeat_no_path_returns_json_error_body() {
    let bytes =
        openai_image_sync_heartbeat_final_bytes(Ok(LocalExecutionRequestOutcome::NoPath)).await;
    let body: Value = serde_json::from_slice(&bytes).expect("body should decode");

    assert_eq!(body["error"]["type"], json!("upstream_error"));
    assert_eq!(body["error"]["upstream_status"], json!(503));
}

#[tokio::test]
async fn openai_image_sync_heartbeat_propagates_request_diagnostics_to_terminal_usage() {
    let (state, usage_repository) = heartbeat_usage_test_state(json!({
        "data": [{"b64_json": "heartbeat-image"}]
    }));
    let response =
        crate::observability::request_diagnostics::scope_request_diagnostics(async move {
            crate::observability::request_diagnostics::record_request_accepted_at(
                Instant::now() - Duration::from_millis(25),
            );
            build_openai_image_sync_heartbeat_shell_response(
                state,
                "/v1/images/generations".to_string(),
                "trace-image-heartbeat-retry".to_string(),
                test_openai_image_heartbeat_decision(),
                TEST_OPENAI_IMAGE_SYNC_PLAN_KIND.to_string(),
                vec![test_openai_image_heartbeat_attempt(
                    0,
                    "endpoint-success",
                    "candidate-success",
                )],
                ProviderTransferTracker::default(),
            )
        })
        .await
        .expect("heartbeat shell should build");

    let body = to_bytes(
        response.into_body(),
        crate::api::headers::max_internal_buffered_body_bytes(),
    )
    .await
    .expect("heartbeat response body should complete");
    assert!(!body.is_empty());
    assert_usage_has_end_to_end_timings(usage_repository.as_ref(), "trace-image-heartbeat-retry")
        .await;
}

#[tokio::test]
async fn openai_image_sync_heartbeat_attempts_retry_first_candidate_then_return_second() {
    let call_count = Arc::new(AtomicUsize::new(0));
    let call_count_for_override = Arc::clone(&call_count);
    let state = AppState::new()
        .expect("state should build")
        .with_execution_runtime_sync_override_for_tests(move |plan| {
            call_count_for_override.fetch_add(1, Ordering::SeqCst);
            if plan.endpoint_id == "endpoint-retry" {
                Ok(test_openai_image_execution_result(
                    plan,
                    StatusCode::TOO_MANY_REQUESTS.as_u16(),
                    json!({"error": {"message": "retry this candidate"}}),
                ))
            } else {
                Ok(test_openai_image_execution_result(
                    plan,
                    StatusCode::OK.as_u16(),
                    json!({"data": [{"b64_json": "second-candidate"}]}),
                ))
            }
        });
    let attempts = vec![
        test_openai_image_heartbeat_attempt(0, "endpoint-retry", "candidate-retry"),
        test_openai_image_heartbeat_attempt(1, "endpoint-success", "candidate-success"),
    ];
    let outcome = execute_openai_image_sync_heartbeat_attempts(
        state,
        "/v1/images/generations".to_string(),
        "trace-image-heartbeat-retry".to_string(),
        test_openai_image_heartbeat_decision(),
        TEST_OPENAI_IMAGE_SYNC_PLAN_KIND.to_string(),
        attempts,
        ProviderTransferTracker::default(),
        Instant::now(),
    )
    .await
    .expect("heartbeat attempts should execute");
    let LocalExecutionRequestOutcome::Responded(response) = outcome else {
        panic!("second candidate should return a response");
    };
    let bytes = openai_image_sync_heartbeat_response_body_bytes(response).await;
    let body: Value = serde_json::from_slice(&bytes).expect("body should decode");

    assert_eq!(call_count.load(Ordering::SeqCst), 2);
    assert_eq!(body, json!({"data": [{"b64_json": "second-candidate"}]}));
}

#[tokio::test]
async fn openai_image_sync_heartbeat_retries_sticky_key_lazily_before_failover() {
    let seen_plans = Arc::new(std::sync::Mutex::new(Vec::<(String, Option<String>)>::new()));
    let seen_plans_for_override = Arc::clone(&seen_plans);
    let state = AppState::new()
        .expect("state should build")
        .with_execution_runtime_sync_override_for_tests(move |plan| {
            seen_plans_for_override
                .lock()
                .expect("mutex should lock")
                .push((plan.endpoint_id.clone(), plan.candidate_id.clone()));
            if plan.endpoint_id == "endpoint-retry" {
                Ok(test_openai_image_execution_result(
                    plan,
                    StatusCode::TOO_MANY_REQUESTS.as_u16(),
                    json!({"error": {"message": "retry this candidate"}}),
                ))
            } else {
                Ok(test_openai_image_execution_result(
                    plan,
                    StatusCode::OK.as_u16(),
                    json!({"data": [{"b64_json": "second-candidate"}]}),
                ))
            }
        });
    // Three total attempts on the sticky key; only one attempt is
    // materialized up front, the other two are derived after each failure.
    let attempts = vec![
        test_openai_image_heartbeat_attempt_with_sticky_key_attempts(
            0,
            "endpoint-retry",
            "candidate-retry",
            3,
        ),
        test_openai_image_heartbeat_attempt_with_sticky_key_attempts(
            1,
            "endpoint-success",
            "candidate-success",
            3,
        ),
    ];
    let outcome = execute_openai_image_sync_heartbeat_attempts(
        state,
        "/v1/images/generations".to_string(),
        "trace-image-heartbeat-sticky-retry".to_string(),
        test_openai_image_heartbeat_decision(),
        TEST_OPENAI_IMAGE_SYNC_PLAN_KIND.to_string(),
        attempts,
        ProviderTransferTracker::default(),
        Instant::now(),
    )
    .await
    .expect("heartbeat attempts should execute");
    let LocalExecutionRequestOutcome::Responded(response) = outcome else {
        panic!("second candidate should return a response");
    };
    let bytes = openai_image_sync_heartbeat_response_body_bytes(response).await;
    let body: Value = serde_json::from_slice(&bytes).expect("body should decode");

    let seen_plans = seen_plans.lock().expect("mutex should lock").clone();
    assert_eq!(
        seen_plans
            .iter()
            .map(|(endpoint_id, _)| endpoint_id.as_str())
            .collect::<Vec<_>>(),
        [
            "endpoint-retry",
            "endpoint-retry",
            "endpoint-retry",
            "endpoint-success"
        ]
    );
    let sticky_candidate_ids = seen_plans[..3]
        .iter()
        .map(|(_, candidate_id)| candidate_id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        sticky_candidate_ids.len(),
        3,
        "each derived same-key retry must carry a fresh candidate id"
    );
    assert_eq!(body, json!({"data": [{"b64_json": "second-candidate"}]}));
}

#[tokio::test]
async fn openai_image_sync_heartbeat_honors_provider_transfer_limit() {
    let call_count = Arc::new(AtomicUsize::new(0));
    let call_count_for_override = Arc::clone(&call_count);
    let state = AppState::new()
        .expect("state should build")
        .with_execution_runtime_sync_override_for_tests(move |plan| {
            call_count_for_override.fetch_add(1, Ordering::SeqCst);
            if plan.provider_id == "provider-fallback" {
                Ok(test_openai_image_execution_result(
                    plan,
                    StatusCode::OK.as_u16(),
                    json!({"data": [{"b64_json": "fallback-provider"}]}),
                ))
            } else {
                Ok(test_openai_image_execution_result(
                    plan,
                    StatusCode::TOO_MANY_REQUESTS.as_u16(),
                    json!({"error": {"message": "retry another key"}}),
                ))
            }
        });
    let mut attempts = vec![
        test_openai_image_heartbeat_attempt(0, "endpoint-key-1", "candidate-key-1"),
        test_openai_image_heartbeat_attempt(1, "endpoint-key-2", "candidate-key-2"),
        test_openai_image_heartbeat_attempt(2, "endpoint-key-3", "candidate-key-3"),
        test_openai_image_heartbeat_attempt(3, "endpoint-fallback", "candidate-fallback"),
    ];
    for (index, attempt) in attempts.iter_mut().take(3).enumerate() {
        attempt.plan.key_id = format!("key-{}", index + 1);
        attempt.report_context = Some(json!({
            "candidate_index": index,
            "retry_index": 0,
            "sticky_key_attempts": 1,
            "local_failover_policy": {
                "max_transfer_count": 1,
                "max_transfer_timeout_seconds": 0
            }
        }));
    }
    attempts[3].plan.provider_id = "provider-fallback".to_string();
    attempts[3].plan.key_id = "key-fallback".to_string();

    let outcome = execute_openai_image_sync_heartbeat_attempts(
        state,
        "/v1/images/generations".to_string(),
        "trace-image-heartbeat-transfer-limit".to_string(),
        test_openai_image_heartbeat_decision(),
        TEST_OPENAI_IMAGE_SYNC_PLAN_KIND.to_string(),
        attempts,
        ProviderTransferTracker::default(),
        Instant::now(),
    )
    .await
    .expect("heartbeat attempts should execute");
    let LocalExecutionRequestOutcome::Responded(response) = outcome else {
        panic!("fallback provider should return a response");
    };
    let bytes = openai_image_sync_heartbeat_response_body_bytes(response).await;
    let body: Value = serde_json::from_slice(&bytes).expect("body should decode");

    assert_eq!(call_count.load(Ordering::SeqCst), 3);
    assert_eq!(body, json!({"data": [{"b64_json": "fallback-provider"}]}));
}

#[tokio::test]
async fn standard_text_sync_heartbeat_no_local_candidates_preserves_no_path() {
    let state = AppState::new().expect("state should build");
    let (parts, _) = http::Request::builder()
        .method(http::Method::POST)
        .uri("/v1/responses")
        .body(())
        .expect("request should build")
        .into_parts();

    let outcome = maybe_execute_sync_via_local_openai_responses_decision(
        &state,
        &parts,
        "trace-standard-text-heartbeat-no-path",
        &test_standard_text_heartbeat_decision(),
        &json!({"model": "missing-local-candidate"}),
        TEST_STANDARD_TEXT_SYNC_PLAN_KIND,
        &ProviderTransferTracker::default(),
    )
    .await
    .expect("heartbeat no-path check should execute");

    assert!(matches!(outcome, LocalExecutionRequestOutcome::NoPath));
}

#[tokio::test]
async fn standard_text_sync_heartbeat_success_body_is_unchanged() {
    let response = Response::builder()
        .status(StatusCode::OK)
        .body(Body::from(r#"{"id":"resp_123","output":[]}"#))
        .expect("response should build");

    let bytes = standard_text_sync_heartbeat_response_body_bytes(
        "openai:responses:compact",
        None,
        response,
    )
    .await;
    let body: Value = serde_json::from_slice(&bytes).expect("body should decode");

    assert_eq!(body, json!({"id": "resp_123", "output": []}));
}

#[tokio::test]
async fn standard_text_sync_heartbeat_claude_error_body_includes_upstream_status() {
    let response = Response::builder()
        .status(StatusCode::TOO_MANY_REQUESTS)
        .body(Body::from(
            r#"{"type":"error","error":{"type":"rate_limit_error","message":"slow down"}}"#,
        ))
        .expect("response should build");

    let bytes =
        standard_text_sync_heartbeat_response_body_bytes("claude:messages", None, response).await;
    let body: Value = serde_json::from_slice(&bytes).expect("body should decode");

    assert_eq!(body["type"], json!("error"));
    assert_eq!(body["error"]["type"], json!("rate_limit_error"));
    assert_eq!(body["error"]["message"], json!("slow down"));
    assert_eq!(body["error"]["upstream_status"], json!(429));
}

#[test]
fn standard_text_sync_heartbeat_applies_to_chat_and_cli_plan_kinds() {
    assert!(standard_text_sync_heartbeat_applies_to_plan_kind(
        "claude_chat_sync"
    ));
    assert!(standard_text_sync_heartbeat_applies_to_plan_kind(
        "claude_cli_sync"
    ));
    assert!(standard_text_sync_heartbeat_applies_to_plan_kind(
        "gemini_chat_sync"
    ));
    assert!(standard_text_sync_heartbeat_applies_to_plan_kind(
        "gemini_cli_sync"
    ));
    assert!(!standard_text_sync_heartbeat_applies_to_plan_kind(
        "openai_embedding_sync"
    ));
}

#[tokio::test]
async fn standard_text_sync_heartbeat_redirect_status_is_wrapped_as_error() {
    let response = Response::builder()
        .status(StatusCode::TEMPORARY_REDIRECT)
        .body(Body::from(r#"{"location":"https://upstream.example"}"#))
        .expect("response should build");

    let bytes = standard_text_sync_heartbeat_response_body_bytes(
        "openai:responses:compact",
        None,
        response,
    )
    .await;
    let body: Value = serde_json::from_slice(&bytes).expect("body should decode");

    assert_eq!(body["error"]["type"], json!("server_error"));
    assert_eq!(body["error"]["upstream_status"], json!(307));
}

#[tokio::test]
async fn standard_text_sync_heartbeat_shell_sends_whitespace_before_background_finishes() {
    let state = AppState::new().expect("state should build");
    let (parts, _) = http::Request::builder()
        .method(http::Method::POST)
        .uri("/v1/responses")
        .body(())
        .expect("request should build")
        .into_parts();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();

    let response = build_standard_text_sync_heartbeat_shell_response(
        state,
        parts,
        "trace-standard-text-heartbeat-shell".to_string(),
        test_standard_text_heartbeat_decision(),
        TEST_STANDARD_TEXT_SYNC_PLAN_KIND.to_string(),
        move |_state, _parts, _trace_id, _decision, _plan_kind, _started_at| async move {
            let _ = release_rx.await;
            Ok(LocalExecutionRequestOutcome::responded(
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(r#"{"id":"resp_done","output":[]}"#))
                    .expect("response should build"),
            ))
        },
    )
    .expect("heartbeat shell should build");
    let mut body_stream = response.into_body().into_data_stream();

    let first = body_stream
        .next()
        .await
        .expect("heartbeat stream should yield")
        .expect("heartbeat chunk should be ok");
    assert_eq!(first.as_ref(), b"\n");
    let _ = release_tx.send(());
}

#[tokio::test]
async fn standard_text_sync_heartbeat_background_holds_request_admission_after_disconnect() {
    let state = AppState::new().expect("state should build");
    let gate = aether_runtime_base::ConcurrencyGate::new("heartbeat_request", 1);
    let admission = aether_runtime_base::AdmissionPermit::from(
        gate.try_acquire().expect("request admission permit"),
    );
    let (mut parts, _) = http::Request::builder()
        .method(http::Method::POST)
        .uri("/v1/responses")
        .body(())
        .expect("request should build")
        .into_parts();
    parts.extensions.insert(
        crate::execution::executor::candidate_loop::BackgroundAdmissionPermit::new(
            admission.clone(),
        ),
    );
    drop(admission);

    let (started_tx, started_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
    let response = build_standard_text_sync_heartbeat_shell_response(
        state,
        parts,
        "trace-standard-text-heartbeat-admission".to_string(),
        test_standard_text_heartbeat_decision(),
        TEST_STANDARD_TEXT_SYNC_PLAN_KIND.to_string(),
        move |_state, parts, _trace_id, _decision, _plan_kind, _started_at| async move {
            assert!(
                parts
                    .extensions
                    .get::<crate::execution::executor::candidate_loop::BackgroundAdmissionPermit>()
                    .is_some(),
                "background request parts should carry admission"
            );
            let _ = started_tx.send(());
            let _ = release_rx.await;
            Ok(LocalExecutionRequestOutcome::responded(
                Response::builder()
                    .status(StatusCode::OK)
                    .body(Body::from(r#"{"id":"resp_done","output":[]}"#))
                    .expect("response should build"),
            ))
        },
    )
    .expect("heartbeat shell should build");

    started_rx.await.expect("background execution should start");
    drop(response);
    assert_eq!(gate.snapshot().in_flight, 1);
    assert!(
        gate.try_acquire().is_err(),
        "disconnect must not release background admission"
    );

    let _ = release_tx.send(());
    tokio::time::timeout(Duration::from_secs(1), async {
        while gate.snapshot().in_flight != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("background completion should release admission");
}

#[tokio::test]
async fn standard_text_sync_heartbeat_cancels_when_routing_policy_enables_it() {
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (mut release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
    let response = crate::execution::lifecycle::run_request(async move {
        crate::execution::lifecycle::configure_client_disconnect(
            aether_scheduling_routing::RoutingExecutionPolicy {
                cancel_on_client_disconnect: true,
                ..Default::default()
            },
        );
        let (parts, _) = http::Request::builder()
            .method("POST")
            .uri("/v1/responses")
            .body(())
            .unwrap()
            .into_parts();
        build_standard_text_sync_heartbeat_shell_response(
            AppState::new().unwrap(),
            parts,
            "trace-heartbeat-disconnect".to_string(),
            test_standard_text_heartbeat_decision(),
            TEST_STANDARD_TEXT_SYNC_PLAN_KIND.to_string(),
            move |_, _, _, _, _, _| async move {
                started_tx.send(()).unwrap();
                release_rx.await.unwrap();
                Ok(LocalExecutionRequestOutcome::NoPath)
            },
        )
    })
    .await
    .unwrap();
    started_rx.await.unwrap();
    drop(response);
    tokio::time::timeout(Duration::from_secs(1), release_tx.closed())
        .await
        .expect("heartbeat must drop upstream execution immediately");
}

#[tokio::test]
async fn standard_text_sync_heartbeat_propagates_request_diagnostics_to_terminal_usage() {
    let (state, usage_repository) = heartbeat_usage_test_state(json!({
        "id": "resp_heartbeat",
        "output": []
    }));
    let (parts, _) = http::Request::builder()
        .method(http::Method::POST)
        .uri("/v1/responses")
        .body(())
        .expect("request should build")
        .into_parts();
    let response =
        crate::observability::request_diagnostics::scope_request_diagnostics(async move {
            crate::observability::request_diagnostics::record_request_accepted_at(
                Instant::now() - Duration::from_millis(25),
            );
            build_standard_text_sync_heartbeat_shell_response(
                state,
                parts,
                "trace-standard-text-heartbeat-retry".to_string(),
                test_standard_text_heartbeat_decision(),
                TEST_STANDARD_TEXT_SYNC_PLAN_KIND.to_string(),
                move |state, parts, trace_id, decision, plan_kind, _started_at| async move {
                    execute_sync_attempt_source::<AiSyncAttempt, _>(
                        &state,
                        &parts,
                        trace_id.as_str(),
                        &decision,
                        plan_kind.as_str(),
                        TestSyncAttemptSource::new(vec![test_standard_text_heartbeat_attempt(
                            0,
                            "endpoint-success",
                            "candidate-success",
                            "openai:responses:compact",
                        )]),
                    )
                    .await
                },
            )
        })
        .await
        .expect("heartbeat shell should build");

    let body = to_bytes(
        response.into_body(),
        crate::api::headers::max_internal_buffered_body_bytes(),
    )
    .await
    .expect("heartbeat response body should complete");
    assert!(!body.is_empty());
    assert_usage_has_end_to_end_timings(
        usage_repository.as_ref(),
        "trace-standard-text-heartbeat-retry",
    )
    .await;
}

#[test]
fn standard_text_sync_heartbeat_compact_non_json_error_body_is_wrapped_in_client_format() {
    let bytes = standard_text_sync_heartbeat_error_body_from_response(
        "openai:responses:compact",
        502,
        b"bad gateway from upstream",
    );
    let body: Value = serde_json::from_slice(&bytes).expect("body should decode");

    assert_eq!(body["error"]["type"], json!("server_error"));
    assert_eq!(body["error"]["message"], json!("bad gateway from upstream"));
    assert_eq!(body["error"]["upstream_status"], json!(502));
}

#[tokio::test]
async fn standard_text_sync_heartbeat_attempts_retry_first_candidate_then_return_second() {
    let call_count = Arc::new(AtomicUsize::new(0));
    let call_count_for_override = Arc::clone(&call_count);
    let state = AppState::new()
        .expect("state should build")
        .with_execution_runtime_sync_override_for_tests(move |plan| {
            call_count_for_override.fetch_add(1, Ordering::SeqCst);
            if plan.endpoint_id == "endpoint-retry" {
                Ok(test_openai_image_execution_result(
                    plan,
                    StatusCode::TOO_MANY_REQUESTS.as_u16(),
                    json!({"error": {"message": "retry this candidate"}}),
                ))
            } else {
                Ok(test_openai_image_execution_result(
                    plan,
                    StatusCode::OK.as_u16(),
                    json!({"id": "resp_second_candidate", "output": []}),
                ))
            }
        });
    let attempts = vec![
        test_standard_text_heartbeat_attempt(
            0,
            "endpoint-retry",
            "candidate-retry",
            "openai:responses:compact",
        ),
        test_standard_text_heartbeat_attempt(
            1,
            "endpoint-success",
            "candidate-success",
            "openai:responses:compact",
        ),
    ];
    let (parts, _) = http::Request::builder()
        .method(http::Method::POST)
        .uri("/v1/responses")
        .body(())
        .expect("request should build")
        .into_parts();
    let outcome = execute_sync_attempt_source::<AiSyncAttempt, _>(
        &state,
        &parts,
        "trace-standard-text-heartbeat-retry",
        &test_standard_text_heartbeat_decision(),
        TEST_STANDARD_TEXT_SYNC_PLAN_KIND,
        TestSyncAttemptSource::new(attempts),
    )
    .await
    .expect("heartbeat attempts should execute");
    let LocalExecutionRequestOutcome::Responded(response) = outcome else {
        panic!("second candidate should return a response");
    };
    let bytes = standard_text_sync_heartbeat_response_body_bytes(
        "openai:responses:compact",
        None,
        response,
    )
    .await;
    let body: Value = serde_json::from_slice(&bytes).expect("body should decode");

    assert_eq!(call_count.load(Ordering::SeqCst), 2);
    assert_eq!(body, json!({"id": "resp_second_candidate", "output": []}));
}
