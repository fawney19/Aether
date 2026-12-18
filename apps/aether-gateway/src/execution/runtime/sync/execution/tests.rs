use super::*;
use aether_data_contracts::repository::candidates::RequestCandidateReadRepository;
use aether_data_contracts::repository::usage::UsageReadRepository;
use aether_data_runtime::repository::candidates::InMemoryRequestCandidateRepository;
use aether_data_runtime::repository::usage::InMemoryUsageReadRepository;
use aether_usage_runtime::UsageRuntimeConfig;
use futures_util::{pin_mut, StreamExt as _};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn test_openai_image_plan(stream: bool) -> ExecutionPlan {
    ExecutionPlan {
        target: Default::default(),
        request_id: "req-1".to_string(),
        candidate_id: Some("candidate-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://chatgpt.com/backend-api/codex/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: aether_contracts::RequestBody::from_json(json!({"stream": true})),
        stream,
        client_api_format: "openai:image".to_string(),
        provider_api_format: "openai:image".to_string(),
        model_name: Some("gpt-image-2".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    }
}

fn test_gemini_chat_plan() -> ExecutionPlan {
    let mut plan = test_openai_image_plan(false);
    plan.client_api_format = "openai:chat".to_string();
    plan.provider_api_format = "gemini:generate_content".to_string();
    plan.model_name = Some("gemini-3-flash-preview".to_string());
    plan
}

fn test_decision() -> GatewayControlDecision {
    GatewayControlDecision::synthetic(
        "/v1/chat/completions",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("chat".to_string()),
        Some("openai:chat".to_string()),
    )
    .with_execution_runtime_candidate(true)
}

#[tokio::test]
async fn implicit_sync_finalize_converts_chat_json_to_namespaced_responses() {
    let decision = GatewayControlDecision::synthetic(
        "/v1/responses",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("responses".to_string()),
        Some("openai:responses".to_string()),
    )
    .with_execution_runtime_candidate(true);
    let report_context = Some(json!({
        "provider_api_format": "openai:chat",
        "client_api_format": "openai:responses",
        "needs_conversion": true,
        "mapped_model": "qwen-upstream",
        "original_request_body": {
            "model": "qwen",
            "tools": [{
                "type": "namespace",
                "name": "mcp__vulnerability_report",
                "description": "reporting tools",
                "tools": [{
                    "type": "function",
                    "name": "vulnerability_report",
                    "description": "write the confirmed report",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "report_path": {"type": "string"}
                        },
                        "required": ["report_path"]
                    },
                    "strict": true
                }]
            }]
        }
    }));
    let provider_body = Some(json!({
        "id": "chatcmpl_namespace_sync",
        "object": "chat.completion",
        "created": 1_777_777_777,
        "model": "qwen-upstream",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "call_report_1",
                    "type": "function",
                    "function": {
                        "name": "vulnerability_report",
                        "arguments": "{\"report_path\":\"reports/sql-001-c1.md\"}"
                    }
                }]
            },
            "finish_reason": "tool_calls"
        }],
        "usage": {
            "prompt_tokens": 10,
            "completion_tokens": 4,
            "total_tokens": 14
        }
    }));

    let implicit = maybe_build_implicit_sync_finalize_outcome(
        "trace-namespace-sync",
        &decision,
        "openai_responses_sync",
        &report_context,
        StatusCode::OK.as_u16(),
        &BTreeMap::from([("content-type".to_string(), "application/json".to_string())]),
        &provider_body,
        &None,
        &None,
    )
    .expect("cross-format sync JSON finalize should not error")
    .expect("cross-format sync JSON should be finalized");
    let response_body = axum::body::to_bytes(implicit.outcome.response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    let response_json: Value =
        serde_json::from_slice(&response_body).expect("response body should be JSON");

    assert_eq!(response_json["object"], "response");
    assert!(response_json.get("choices").is_none());
    assert_eq!(response_json["output"][0]["type"], "function_call");
    assert_eq!(response_json["output"][0]["name"], "vulnerability_report");
    assert_eq!(
        response_json["output"][0]["namespace"],
        "mcp__vulnerability_report"
    );
    assert_eq!(response_json["output"][0]["call_id"], "call_report_1");
}

#[test]
fn implicit_sync_finalize_leaves_same_format_json_on_passthrough_path() {
    let report_context = Some(json!({
        "provider_api_format": "openai:responses",
        "client_api_format": "openai:responses",
        "needs_conversion": false
    }));
    let body_json = Some(json!({
        "id": "resp_same_format",
        "object": "response",
        "status": "completed",
        "output": []
    }));

    let outcome = maybe_build_implicit_sync_finalize_outcome(
        "trace-same-format-sync",
        &GatewayControlDecision::synthetic(
            "/v1/responses",
            Some("ai_public".to_string()),
            Some("openai".to_string()),
            Some("responses".to_string()),
            Some("openai:responses".to_string()),
        ),
        "openai_responses_sync",
        &report_context,
        StatusCode::OK.as_u16(),
        &BTreeMap::new(),
        &body_json,
        &None,
        &None,
    )
    .expect("same-format sync JSON guard should not error");

    assert!(outcome.is_none());
}

#[tokio::test]
async fn oversized_upstream_response_builds_claude_502_retry_fallback() {
    let mut plan = test_openai_image_plan(false);
    plan.client_api_format = "claude:messages".to_string();
    plan.provider_api_format = "claude:messages".to_string();
    let decision = GatewayControlDecision::synthetic(
        "/v1/messages",
        Some("ai_public".to_string()),
        Some("claude".to_string()),
        Some("messages".to_string()),
        Some("claude:messages".to_string()),
    )
    .with_execution_runtime_candidate(true);
    let failure = SyncExecutionFailure::from_transport(
        ExecutionRuntimeTransportError::UpstreamResponseTooLarge {
            phase: crate::execution::runtime::transport::UpstreamResponseBodyPhase::Wire,
            limit_bytes: 8,
        },
    );

    assert_eq!(failure.status_code, Some(StatusCode::BAD_GATEWAY.as_u16()));
    assert_eq!(
        failure.fallback_kind,
        Some(SyncExecutionFailureFallbackKind::UpstreamResponseTooLarge)
    );
    let mut retry_scope = AiAttemptRetryScope::Provider;
    let mut retry_fallback = None;
    {
        let mut retry_scope_out = Some(&mut retry_scope);
        let mut retry_fallback_out = Some(&mut retry_fallback);
        maybe_store_sync_execution_failure_fallback(
            &failure,
            &plan,
            "trace-too-large",
            &decision,
            &mut retry_scope_out,
            &mut retry_fallback_out,
        )
        .expect("fallback response should build");
    }

    assert_eq!(retry_scope, AiAttemptRetryScope::Candidate);
    let response = retry_fallback.expect("oversized response should provide a fallback");

    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    let body = to_bytes(response.into_body(), 1024)
        .await
        .expect("fallback body should read");
    let body: Value = serde_json::from_slice(&body).expect("fallback body should be json");
    assert_eq!(body["type"], "error");
    assert_eq!(body["error"]["type"], "upstream_error");
    assert_eq!(body["error"]["message"], "Upstream response too large");
}

fn test_kiro_sync_plan() -> ExecutionPlan {
    ExecutionPlan {
        target: Default::default(),
        request_id: "req-kiro-sync-cache-1".to_string(),
        candidate_id: Some("candidate-kiro-sync-cache-1".to_string()),
        provider_name: Some("Kiro".to_string()),
        provider_id: "provider-kiro-sync-1".to_string(),
        endpoint_id: "endpoint-kiro-sync-1".to_string(),
        key_id: "key-kiro-sync-1".to_string(),
        method: "POST".to_string(),
        url: "https://kiro.example/generateAssistantResponse".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: aether_contracts::RequestBody::from_json(json!({
            "model": "claude-sonnet-4",
            "messages": [{"role": "user", "content": "hello kiro"}],
        })),
        stream: false,
        client_api_format: "claude:messages".to_string(),
        provider_api_format: "claude:messages".to_string(),
        model_name: Some("claude-sonnet-4".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    }
}

fn test_kiro_sync_cacheable_request_body() -> serde_json::Value {
    json!({
        "model": "claude-sonnet-4",
        "system": [{
            "type": "text",
            "text": format!("sync cacheable prompt {}", "cacheable prompt chunk ".repeat(300)),
            "cache_control": {"type": "ephemeral"}
        }],
        "messages": [{"role": "user", "content": "reuse this Kiro prompt"}]
    })
}

#[test]
fn invalid_gemini_provider_success_uses_plan_format_when_context_is_missing() {
    let plan = test_gemini_chat_plan();
    let body = json!({
        "candidates": [{
            "content": {"role": "model"},
            "finishReason": "MAX_TOKENS"
        }],
        "usageMetadata": {
            "promptTokenCount": 8,
            "candidatesTokenCount": 1,
            "thoughtsTokenCount": 25,
            "totalTokenCount": 34
        }
    });

    let message =
        invalid_gemini_provider_success_message(&plan, None, StatusCode::OK.as_u16(), Some(&body))
            .expect("empty Gemini 200 response should be rejected from plan format");

    assert!(message.contains("visible model output"));
}

#[test]
fn invalid_gemini_provider_success_accepts_thought_only_max_tokens() {
    let plan = test_gemini_chat_plan();
    let body = json!({
        "candidates": [{
            "content": {
                "role": "model",
                "parts": [{"text": "hidden plan", "thought": true}]
            },
            "finishReason": "MAX_TOKENS"
        }],
        "usageMetadata": {
            "promptTokenCount": 8,
            "candidatesTokenCount": 0,
            "thoughtsTokenCount": 24,
            "totalTokenCount": 32
        }
    });

    let message =
        invalid_gemini_provider_success_message(&plan, None, StatusCode::OK.as_u16(), Some(&body));

    assert!(message.is_none());
}

#[test]
fn invalid_gemini_provider_stream_success_accepts_signature_only_reasoning_exhaustion() {
    let plan = test_gemini_chat_plan();
    let report_context = json!({
        "has_envelope": true,
        "envelope_name": "antigravity:v1internal",
        "provider_api_format": "gemini:generate_content",
    });
    let body = concat!(
            "data: {\"response\":{\"responseId\":\"resp_signature_only_123\",\"modelVersion\":\"gemini-3.7-flash-tiered\",",
            "\"candidates\":[{\"index\":0,\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"\",\"thoughtSignature\":\"opaque-thought-signature\"}]},\"finishReason\":\"MAX_TOKENS\"}],",
            "\"usageMetadata\":{\"promptTokenCount\":22,\"thoughtsTokenCount\":29,\"totalTokenCount\":51}},",
            "\"traceId\":\"trace-signature-only\"}\n\n",
        );

    let message = invalid_gemini_provider_stream_success_message(
        &plan,
        Some(&report_context),
        StatusCode::OK.as_u16(),
        None,
        body.as_bytes(),
        true,
    );

    assert!(message.is_none());
}

#[test]
fn invalid_gemini_provider_success_error_is_retryable_candidate_failure() {
    let error =
        invalid_gemini_provider_success_execution_error(INVALID_GEMINI_PROVIDER_SUCCESS_MESSAGE);

    assert_eq!(error.kind, ExecutionErrorKind::Upstream5xx);
    assert_eq!(error.phase, ExecutionPhase::Finalize);
    assert_eq!(error.upstream_status, Some(StatusCode::OK.as_u16()));
    assert!(error.retryable);
    assert!(error.failover_recommended);
}

#[test]
fn invalid_gemini_provider_success_accepts_antigravity_chunks_with_visible_output() {
    let plan = test_gemini_chat_plan();
    let report_context = json!({
        "has_envelope": true,
        "envelope_name": "antigravity:v1internal",
        "provider_api_format": "gemini:generate_content",
    });
    let body = json!({
        "chunks": [{
            "response": {
                "responseId": "resp_antigravity_chunks_123",
                "candidates": [{
                    "content": {
                        "parts": [{"text": "Hello Gemini"}],
                        "role": "model"
                    },
                    "finishReason": "STOP",
                    "index": 0
                }],
                "modelVersion": "gemini-3-flash-agent",
                "usageMetadata": {
                    "promptTokenCount": 2,
                    "candidatesTokenCount": 2,
                    "totalTokenCount": 4
                }
            },
            "traceId": "trace-antigravity-chunks"
        }],
        "metadata": {
            "stream": true,
            "stored_chunks": 1,
            "total_chunks": 1
        }
    });

    let message = invalid_gemini_provider_success_message(
        &plan,
        Some(&report_context),
        StatusCode::OK.as_u16(),
        Some(&body),
    );

    assert!(message.is_none());
}

#[test]
fn invalid_gemini_provider_success_unwraps_gemini_cli_v1internal_envelope() {
    let plan = test_gemini_chat_plan();
    let report_context = json!({
        "has_envelope": true,
        "envelope_name": "gemini_cli:v1internal",
        "provider_api_format": "gemini:generate_content",
    });
    let body = json!({
        "response": {
            "candidates": [{
                "content": {
                    "role": "model",
                    "parts": [{"text": "Hello from Gemini CLI"}]
                },
                "finishReason": "STOP"
            }]
        },
        "remainingCredits": 41,
        "consumedCredits": 1,
        "traceId": "trace-upstream-sync-1"
    });

    let message = invalid_gemini_provider_success_message(
        &plan,
        Some(&report_context),
        StatusCode::OK.as_u16(),
        Some(&body),
    );

    assert!(message.is_none());
}

#[test]
fn forced_sync_abort_message_does_not_copy_internal_error_details() {
    let secret = "https://user:password@example.test/v1?api_key=should-not-persist";
    let error = GatewayError::Internal(secret.to_string());

    let message = persisted_sync_abort_message(&error);
    assert_eq!(
        message,
        "local sync attempt aborted before terminal finalization: internal error"
    );
    assert!(!message.contains("password"));
    assert!(!message.contains("api_key"));
}

#[tokio::test]
async fn sync_attempt_terminal_guard_marks_dropped_pending_attempt_cancelled() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = AppState::new()
        .expect("gateway state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_request_candidate_and_usage_repository_for_tests(
                Arc::clone(&request_candidate_repository),
                Arc::clone(&usage_repository),
            ),
        )
        .with_usage_runtime_for_tests(UsageRuntimeConfig {
            enabled: true,
            ..UsageRuntimeConfig::default()
        });
    let mut plan = test_openai_image_plan(false);
    plan.request_id = "sync-cancel-guard-request".to_string();
    plan.candidate_id = None;
    let mut report_context = Some(json!({
        "candidate_index": 0,
        "retry_index": 0,
        "user_id": "user-cancel",
        "api_key_id": "api-key-cancel",
        "client_api_format": "openai:image",
        "provider_api_format": "openai:image",
        "request_path": "/v1/images/generations",
        "request_path_and_query": "/v1/images/generations",
        "upstream_url": "https://example.test/v1/images/generations",
        "mapped_model": "gpt-image-2",
    }));

    ensure_execution_request_candidate_slot(&state, &mut plan, &mut report_context).await;
    let candidate_started_at = Instant::now();
    let started_at = current_request_candidate_unix_ms();
    state.usage_runtime.record_pending(
        state.usage_lifecycle_data_state().as_ref(),
        build_lifecycle_usage_seed(&plan, report_context.as_ref()),
    );
    record_local_request_candidate_status(
        &state,
        &plan,
        report_context.as_ref(),
        SchedulerRequestCandidateStatusUpdate {
            status: RequestCandidateStatus::Pending,
            status_code: None,
            error_type: None,
            error_message: None,
            latency_ms: None,
            started_at_unix_ms: Some(started_at),
            finished_at_unix_ms: None,
        },
    )
    .await;

    crate::observability::request_diagnostics::scope_request_diagnostics(async {
        crate::observability::request_diagnostics::record_request_accepted_at(
            Instant::now() - Duration::from_millis(25),
        );
        let _guard = SyncAttemptTerminalGuard::new(
            &state,
            &plan,
            report_context.clone(),
            started_at,
            candidate_started_at,
        );
    })
    .await;

    let mut stored_usage = None;
    for _ in 0..50 {
        if let Some(usage) = usage_repository
            .find_by_request_id("sync-cancel-guard-request")
            .await
            .expect("usage should read")
        {
            if usage.status == "cancelled" {
                stored_usage = Some(usage);
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let stored_usage = stored_usage.expect("cancelled usage should be recorded");
    assert_eq!(stored_usage.status, "cancelled");
    assert_eq!(stored_usage.billing_status, "void");
    assert_eq!(stored_usage.status_code, Some(499));
    assert_eq!(stored_usage.error_category.as_deref(), Some("cancelled"));
    let request_metadata = stored_usage
        .request_metadata
        .as_ref()
        .expect("cancelled usage should retain request diagnostics");
    assert!(request_metadata
        .get("end_to_end_time_ms")
        .and_then(Value::as_u64)
        .is_some());
    assert!(request_metadata
        .get("end_to_end_first_byte_time_ms")
        .is_none());

    let stored_candidates = request_candidate_repository
        .list_by_request_id("sync-cancel-guard-request")
        .await
        .expect("request candidates should read");
    assert_eq!(stored_candidates.len(), 1);
    assert_eq!(
        stored_candidates[0].status,
        RequestCandidateStatus::Cancelled
    );
    assert_eq!(stored_candidates[0].status_code, Some(499));
    assert_eq!(
        stored_candidates[0].error_type.as_deref(),
        Some("local_sync_attempt_cancelled")
    );
}

#[tokio::test]
async fn sync_direct_response_start_marks_usage_and_candidate_active_before_body_finishes() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = AppState::new()
        .expect("gateway state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_request_candidate_and_usage_repository_for_tests(
                Arc::clone(&request_candidate_repository),
                Arc::clone(&usage_repository),
            ),
        )
        .with_usage_runtime_for_tests(UsageRuntimeConfig {
            enabled: true,
            ..UsageRuntimeConfig::default()
        });

    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("local addr should resolve");
    let (headers_tx, headers_rx) = tokio::sync::oneshot::channel();
    let (body_tx, body_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("client should connect");
        let mut request = [0_u8; 4096];
        let _ = socket
            .read(&mut request)
            .await
            .expect("request should read");
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 11\r\n\r\n",
            )
            .await
            .expect("headers should write");
        socket.flush().await.expect("headers should flush");
        let _ = headers_tx.send(());
        let _ = body_rx.await;
        socket
            .write_all(br#"{"ok":true}"#)
            .await
            .expect("body should write");
    });

    let mut plan = test_gemini_chat_plan();
    plan.request_id = "sync-response-start-active-request".to_string();
    plan.candidate_id = Some("sync-response-start-active-candidate".to_string());
    plan.url = format!("http://{addr}/chat");
    plan.provider_api_format = "openai:chat".to_string();
    plan.model_name = Some("gpt-5".to_string());
    plan.body = aether_contracts::RequestBody::from_json(json!({
        "model": "gpt-5",
        "messages": [{"role": "user", "content": "slow body"}],
    }));
    let report_context = Some(json!({
        "candidate_index": 0,
        "retry_index": 0,
        "user_id": "user-active",
        "api_key_id": "api-key-active",
        "client_api_format": "openai:chat",
        "provider_api_format": "openai:chat",
        "request_path": "/v1/chat/completions",
        "request_path_and_query": "/v1/chat/completions",
        "upstream_url": plan.url.clone(),
        "mapped_model": "gpt-5",
    }));
    let started_at = current_request_candidate_unix_ms();
    state
        .usage_runtime
        .record_pending_direct(
            state.usage_lifecycle_data_state().as_ref(),
            build_lifecycle_usage_seed(&plan, report_context.as_ref()),
        )
        .await;
    record_local_request_candidate_status(
        &state,
        &plan,
        report_context.as_ref(),
        SchedulerRequestCandidateStatusUpdate {
            status: RequestCandidateStatus::Pending,
            status_code: None,
            error_type: None,
            error_message: None,
            latency_ms: None,
            started_at_unix_ms: Some(started_at),
            finished_at_unix_ms: None,
        },
    )
    .await;

    let state_for_exec = state.clone();
    let plan_for_exec = plan.clone();
    let report_context_for_exec = report_context.clone();
    let exec = tokio::spawn(async move {
        execute_direct_sync_runtime_candidate(
            &state_for_exec,
            &plan_for_exec,
            report_context_for_exec.as_ref(),
            "trace-response-start-active",
            "openai_chat_sync",
            started_at,
            "sync-response-start-active-request",
            plan_for_exec.candidate_id.as_deref(),
            "openai",
            "endpoint-1",
            "key-1",
            "gpt-5",
            "0",
            None,
        )
        .await
    });

    headers_rx.await.expect("headers should be written");
    let mut active_usage = None;
    for _ in 0..50 {
        if let Some(usage) = usage_repository
            .find_by_request_id("sync-response-start-active-request")
            .await
            .expect("usage should read")
        {
            if usage.status == "streaming" {
                active_usage = Some(usage);
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let active_usage = active_usage.expect("usage should become active before body finishes");
    assert_eq!(active_usage.status_code, Some(200));
    assert!(active_usage.first_byte_time_ms.is_some());
    assert!(active_usage.response_time_ms.is_some());

    let stored_candidates = request_candidate_repository
        .list_by_request_id("sync-response-start-active-request")
        .await
        .expect("candidate should read");
    let active_candidate = stored_candidates
        .iter()
        .find(|candidate| candidate.id == "sync-response-start-active-candidate")
        .expect("candidate should exist");
    assert_eq!(active_candidate.status, RequestCandidateStatus::Streaming);
    assert_eq!(active_candidate.status_code, Some(200));

    let _ = body_tx.send(());
    let result = tokio::time::timeout(Duration::from_secs(2), exec)
        .await
        .expect("sync execution should finish")
        .expect("sync execution task should not panic")
        .expect("sync execution should succeed");
    assert_eq!(result.status_code, 200);
    server.abort();
}

#[tokio::test]
async fn sync_execution_active_marks_usage_before_response_headers() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = AppState::new()
        .expect("gateway state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_request_candidate_and_usage_repository_for_tests(
                Arc::clone(&request_candidate_repository),
                Arc::clone(&usage_repository),
            ),
        )
        .with_usage_runtime_for_tests(UsageRuntimeConfig {
            enabled: true,
            ..UsageRuntimeConfig::default()
        });

    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("local addr should resolve");
    let (request_seen_tx, request_seen_rx) = tokio::sync::oneshot::channel();
    let (finish_tx, finish_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("client should connect");
        let mut request = [0_u8; 4096];
        let _ = socket
            .read(&mut request)
            .await
            .expect("request should read");
        let _ = request_seen_tx.send(());
        let _ = finish_rx.await;
        socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 11\r\n\r\n{\"ok\":true}",
                )
                .await
                .expect("response should write");
    });

    let mut plan = test_gemini_chat_plan();
    plan.request_id = "sync-active-before-headers-request".to_string();
    plan.candidate_id = Some("sync-active-before-headers-candidate".to_string());
    plan.url = format!("http://{addr}/chat");
    plan.provider_name = Some("OpenAI".to_string());
    plan.provider_api_format = "openai:chat".to_string();
    plan.model_name = Some("gpt-5".to_string());
    plan.body = aether_contracts::RequestBody::from_json(json!({
        "model": "gpt-5",
        "messages": [{"role": "user", "content": "slow headers"}],
    }));
    let report_context = Some(json!({
        "candidate_index": 0,
        "retry_index": 0,
        "user_id": "user-active-before-headers",
        "api_key_id": "api-key-active-before-headers",
        "candidate_id": "sync-active-before-headers-candidate",
        "provider_id": "provider-1",
        "endpoint_id": "endpoint-1",
        "key_id": "key-1",
        "provider_name": "OpenAI",
        "client_api_format": "openai:chat",
        "provider_api_format": "openai:chat",
        "request_path": "/v1/chat/completions",
        "request_path_and_query": "/v1/chat/completions",
        "upstream_url": plan.url.clone(),
        "mapped_model": "gpt-5",
    }));
    let state_for_exec = state.clone();
    let plan_for_exec = plan.clone();
    let report_context_for_exec = report_context.clone();
    let exec = tokio::spawn(async move {
        execute_sync_attempt(
            &state_for_exec,
            "/v1/chat/completions",
            plan_for_exec,
            "trace-active-before-headers",
            &test_decision(),
            "openai_chat_sync",
            Some("openai_chat_sync".to_string()),
            report_context_for_exec,
        )
        .await
    });

    request_seen_rx
        .await
        .expect("upstream request should be observed");
    let mut active_usage = None;
    for _ in 0..50 {
        if let Some(usage) = usage_repository
            .find_by_request_id("sync-active-before-headers-request")
            .await
            .expect("usage should read")
        {
            if usage.status == "streaming" {
                active_usage = Some(usage);
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let active_usage = active_usage.expect("usage should become active before upstream headers");
    assert_eq!(active_usage.status_code, None);
    assert_eq!(active_usage.first_byte_time_ms, None);
    assert_eq!(active_usage.response_time_ms, None);

    let stored_candidates = request_candidate_repository
        .list_by_request_id("sync-active-before-headers-request")
        .await
        .expect("candidate should read");
    let active_candidate = stored_candidates
        .iter()
        .find(|candidate| candidate.id == "sync-active-before-headers-candidate")
        .expect("candidate should exist");
    assert_eq!(active_candidate.status, RequestCandidateStatus::Streaming);
    assert_eq!(active_candidate.status_code, None);
    assert!(active_candidate.started_at_unix_ms.is_some());
    assert!(active_candidate.finished_at_unix_ms.is_none());

    let _ = finish_tx.send(());
    let response = tokio::time::timeout(Duration::from_secs(2), exec)
        .await
        .expect("sync execution should finish")
        .expect("sync execution task should not panic")
        .expect("sync execution should succeed")
        .expect("sync execution should produce a response");
    assert_eq!(response.status(), StatusCode::OK);
    server.abort();
}

#[test]
fn kiro_sync_report_context_seeds_input_tokens_from_original_request_body() {
    let plan = test_kiro_sync_plan();
    let mut report_context = Some(json!({
        "original_request_body": test_kiro_sync_cacheable_request_body(),
    }));

    seed_kiro_sync_report_context_input_tokens(&plan, &mut report_context);

    assert!(report_context
        .as_ref()
        .and_then(|value| value.get("input_tokens"))
        .and_then(Value::as_u64)
        .is_some_and(|tokens| tokens > 0));
}

#[tokio::test]
async fn kiro_sync_report_context_applies_prompt_cache_usage_from_tracker() {
    let state = AppState::new().expect("gateway state should build");
    let plan = test_kiro_sync_plan();

    let mut first_report_context = Some(json!({
        "original_request_body": test_kiro_sync_cacheable_request_body(),
        "kiro_simulated_cache_enabled": true,
    }));
    seed_kiro_sync_report_context_input_tokens(&plan, &mut first_report_context);
    seed_kiro_sync_report_context_prompt_cache_usage(&state, &plan, &mut first_report_context)
        .await;
    let first_creation = first_report_context
        .as_ref()
        .and_then(|value| value.get("cache_creation_input_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let first_read = first_report_context
        .as_ref()
        .and_then(|value| value.get("cache_read_input_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or_default();
    assert!(first_creation > 0);
    assert_eq!(first_read, 0);

    let mut second_report_context = Some(json!({
        "original_request_body": test_kiro_sync_cacheable_request_body(),
        "kiro_simulated_cache_enabled": true,
    }));
    seed_kiro_sync_report_context_input_tokens(&plan, &mut second_report_context);
    seed_kiro_sync_report_context_prompt_cache_usage(&state, &plan, &mut second_report_context)
        .await;
    let second_creation = second_report_context
        .as_ref()
        .and_then(|value| value.get("cache_creation_input_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let second_read = second_report_context
        .as_ref()
        .and_then(|value| value.get("cache_read_input_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or_default();
    assert_eq!(second_creation, 0);
    assert!(second_read > 0);
}

#[tokio::test]
async fn json_whitespace_heartbeat_stream_prefixes_final_json() {
    let (tx, rx) = mpsc::channel::<Result<Bytes, IoError>>(1);
    tx.send(Ok(Bytes::from_static(br#"{"data":[]}"#)))
        .await
        .expect("final body should send");
    drop(tx);

    let body = to_bytes(
        Body::from_stream(build_json_whitespace_heartbeat_stream(
            rx,
            Duration::from_secs(60),
            None,
        )),
        usize::MAX,
    )
    .await
    .expect("body should collect");

    assert!(body.starts_with(b"\n"));
    let parsed: Value = serde_json::from_slice(&body).expect("leading whitespace is valid JSON");
    assert_eq!(parsed, json!({"data": []}));
}

#[tokio::test]
async fn json_whitespace_heartbeat_stream_emits_interval_whitespace() {
    let (tx, rx) = mpsc::channel::<Result<Bytes, IoError>>(1);
    let stream = build_json_whitespace_heartbeat_stream(rx, Duration::from_millis(5), None);
    pin_mut!(stream);

    let first = stream
        .next()
        .await
        .expect("initial whitespace")
        .expect("initial whitespace ok");
    assert_eq!(first, Bytes::from_static(b"\n"));

    let second = tokio::time::timeout(Duration::from_millis(100), stream.next())
        .await
        .expect("interval heartbeat")
        .expect("interval heartbeat item")
        .expect("interval heartbeat ok");
    assert_eq!(second, Bytes::from_static(b"\n"));

    tx.send(Ok(Bytes::from_static(br#"{"data":[{"b64_json":"x"}]}"#)))
        .await
        .expect("final body should send");
    let final_body = tokio::time::timeout(Duration::from_millis(100), stream.next())
        .await
        .expect("final body")
        .expect("final body item")
        .expect("final body ok");
    assert_eq!(
        serde_json::from_slice::<Value>(&final_body).expect("final body json"),
        json!({"data": [{"b64_json": "x"}]})
    );
}

#[test]
fn openai_image_sync_sse_parser_tracks_partial_and_completed_frames() {
    let partial = parse_openai_image_sync_sse_frame(
            concat!(
                "event: response.image_generation_call.partial_image\n",
                "data: {\"type\":\"response.image_generation_call.partial_image\",\"partial_image_index\":0}\n\n"
            )
            .as_bytes(),
        )
        .expect("partial frame");
    assert_eq!(
        partial.event_name,
        "response.image_generation_call.partial_image"
    );
    assert!(partial.is_partial_image);
    assert_eq!(
        partial.client_visible_event,
        Some("image_generation.partial_image")
    );

    let completed = parse_openai_image_sync_sse_frame(
        b"data: {\"type\":\"response.completed\",\"response\":{}}\n\n",
    )
    .expect("completed frame");
    assert_eq!(completed.event_name, "response.completed");
    assert!(completed.is_completed);
    assert_eq!(
        completed.client_visible_event,
        Some("image_generation.completed")
    );
}

#[test]
fn openai_image_sync_progress_tracks_upstream_stream_without_json_heartbeat_wrapper() {
    let plan = test_openai_image_plan(false);
    let report_context = json!({"upstream_is_stream": true});

    assert!(should_track_openai_image_sync_upstream_sse(
        OPENAI_IMAGE_SYNC_PLAN_KIND,
        &plan,
        Some(&report_context),
    ));
    assert!(!should_enable_openai_image_sync_json_heartbeat(
        OPENAI_IMAGE_SYNC_PLAN_KIND,
        &plan,
        Some(&report_context),
    ));
}

#[test]
fn openai_image_sync_progress_ignores_non_stream_upstream() {
    let plan = test_openai_image_plan(false);
    let report_context = json!({"upstream_is_stream": false});

    assert!(!should_track_openai_image_sync_upstream_sse(
        OPENAI_IMAGE_SYNC_PLAN_KIND,
        &plan,
        Some(&report_context),
    ));
    assert!(!should_enable_openai_image_sync_json_heartbeat(
        OPENAI_IMAGE_SYNC_PLAN_KIND,
        &plan,
        Some(&report_context),
    ));
}

#[tokio::test]
async fn openai_image_sync_json_heartbeat_hides_internal_error_details() {
    let secret = "https://user:password@example.test/private?api_key=top-secret";
    let bytes = openai_image_sync_json_heartbeat_final_bytes(Err(GatewayError::Internal(
        secret.to_string(),
    )))
    .await;

    let body: Value = serde_json::from_slice(&bytes).expect("heartbeat error body is JSON");
    assert_eq!(
        body.pointer("/error/message").and_then(Value::as_str),
        Some("sync image execution failed")
    );
    let body_text = String::from_utf8(bytes).expect("heartbeat body is UTF-8");
    assert!(!body_text.contains(secret));
    assert!(!body_text.contains("top-secret"));
}
