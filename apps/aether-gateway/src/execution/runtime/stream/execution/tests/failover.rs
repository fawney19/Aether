use super::*;

#[test]
fn non_json_upstream_error_body_is_not_projected_to_clients() {
    let secret = b"Bearer upstream-secret https://user:password@example.test/private";
    let body = wrap_non_json_binary_stream_error_for_client(
        "openai_chat_stream",
        &BTreeMap::from([("content-type".to_string(), "text/plain".to_string())]),
        secret,
    )
    .expect("error body projection should succeed")
    .expect("non-JSON errors should receive a client projection");

    assert_eq!(body["error"]["message"], "Upstream request failed");
    assert!(!body.to_string().contains("upstream-secret"));
    assert!(!body.to_string().contains("password"));
}

async fn execute_prefetched_codex_cyber_policy_failure(
    continue_failover: bool,
) -> Option<axum::http::Response<Body>> {
    let request_id = if continue_failover {
        "req-cyber-policy-retry"
    } else {
        "req-cyber-policy-stop"
    };
    let plan = codex_cyber_policy_plan(request_id);
    let provider_catalog = provider_catalog_for_plan(&plan, None);
    let data_state = crate::data::GatewayDataState::with_provider_transport_reader_for_tests(
        Arc::new(provider_catalog),
        DEVELOPMENT_ENCRYPTION_KEY,
    );
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(data_state);
    let upstream_setup = "event: response.created\ndata: {\"type\":\"response.created\"}\n\n";
    let upstream_error = "event: response.failed\ndata: {\"type\":\"response.failed\",\"response\":{\"status\":\"failed\",\"error\":{\"type\":\"invalid_request\",\"message\":\"cyber policy rejected the request\",\"code\":\"cyber_policy_violation\",\"param\":\"input\"}}}\n\n";
    let frame_stream = stream! {
        yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
            frame_type: StreamFrameType::Headers,
            payload: StreamFramePayload::Headers {
                status_code: 200,
                headers: BTreeMap::from([(
                    "content-type".to_string(),
                    "text/event-stream".to_string(),
                )]),
                response_observation: None,
            },
        }));
        yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
            frame_type: StreamFrameType::Data,
            payload: StreamFramePayload::Data {
                chunk_b64: None,
                text: Some(upstream_setup.to_string()),
            },
        }));
        yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
            frame_type: StreamFrameType::Data,
            payload: StreamFramePayload::Data {
                chunk_b64: None,
                text: Some(upstream_error.to_string()),
            },
        }));
        yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame::eof()));
    }
    .boxed();

    execute_stream_from_frame_stream(
        &state,
        plan,
        &format!("trace-{request_id}"),
        &test_decision(),
        "openai_responses_stream",
        Some("openai_responses_stream_success".to_string()),
        Some(json!({
            "request_id": request_id,
            "candidate_id": format!("candidate-{request_id}"),
            "candidate_index": 0,
            "retry_index": 0,
            "provider_api_format": "openai:responses",
            "client_api_format": "openai:responses",
            "routing_execution_policy": {
                "cyber_continue_failover": continue_failover
            }
        })),
        crate::infrastructure::clock::current_unix_ms(),
        Instant::now(),
        RequestStageTrace::from_env(),
        true,
        frame_stream,
        None,
    )
    .await
    .expect("execution should succeed")
}

async fn execute_prefetched_transport_failure(
    stop_on_transport_errors: bool,
) -> AiAttemptExecutionOutcome<axum::http::Response<Body>> {
    let request_id = if stop_on_transport_errors {
        "req-prefetch-transport-stop"
    } else {
        "req-prefetch-transport-retry"
    };
    let plan = native_anthropic_stream_plan(request_id);
    let provider_config = stop_on_transport_errors.then(|| {
        json!({
            "failover_rules": {
                "stop_on_transport_errors": true,
            }
        })
    });
    let provider_catalog = provider_catalog_for_plan(&plan, provider_config);
    let data_state = crate::data::GatewayDataState::with_provider_transport_reader_for_tests(
        Arc::new(provider_catalog),
        DEVELOPMENT_ENCRYPTION_KEY,
    );
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(data_state);
    let frame_stream = stream! {
        yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
            frame_type: StreamFrameType::Headers,
            payload: StreamFramePayload::Headers {
                status_code: 200,
                headers: BTreeMap::from([(
                    "content-type".to_string(),
                    "text/event-stream".to_string(),
                )]),
                response_observation: None,
            },
        }));
        yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
            frame_type: StreamFrameType::Error,
            payload: StreamFramePayload::Error {
                error: ExecutionError {
                    kind: ExecutionErrorKind::Internal,
                    phase: ExecutionPhase::StreamRead,
                    message: "connection reset before first body byte".to_string(),
                    upstream_status: None,
                    retryable: true,
                    failover_recommended: true,
                },
            },
        }));
    }
    .boxed();
    let mut retry_scope = AiAttemptRetryScope::Provider;
    let response = execute_stream_from_frame_stream_with_retry_scope(
        &state,
        plan,
        &format!("trace-{request_id}"),
        &test_decision(),
        "claude_chat_stream",
        Some("claude_chat_stream_success".to_string()),
        Some(json!({
            "request_id": request_id,
            "candidate_id": format!("candidate-{request_id}"),
            "candidate_index": 0,
            "retry_index": 0,
            "provider_api_format": "claude:messages",
            "client_api_format": "claude:messages"
        })),
        crate::infrastructure::clock::current_unix_ms(),
        Instant::now(),
        RequestStageTrace::from_env(),
        true,
        frame_stream,
        false,
        None,
        Some(&mut retry_scope),
        None,
        None,
    )
    .await
    .expect("prefetch transport execution should resolve");

    match response {
        Some(response) => AiAttemptExecutionOutcome::Responded(response),
        None => AiAttemptExecutionOutcome::Retry {
            scope: retry_scope,
            fallback_response: None,
        },
    }
}

async fn execute_prefetched_http_status_failure(
    continue_failover: bool,
) -> AiAttemptExecutionOutcome<axum::http::Response<Body>> {
    let request_id = if continue_failover {
        "req-prefetch-http-continue"
    } else {
        "req-prefetch-http-stop"
    };
    let plan = native_anthropic_stream_plan(request_id);
    let failover_rules = if continue_failover {
        json!({"continue_status_codes": [500]})
    } else {
        json!({"stop_status_codes": [500]})
    };
    let provider_catalog = provider_catalog_for_plan(
        &plan,
        Some(json!({
            "failover_rules": failover_rules,
        })),
    );
    let data_state = crate::data::GatewayDataState::with_provider_transport_reader_for_tests(
        Arc::new(provider_catalog),
        DEVELOPMENT_ENCRYPTION_KEY,
    );
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(data_state);
    let frame_stream = stream! {
        yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
            frame_type: StreamFrameType::Headers,
            payload: StreamFramePayload::Headers {
                status_code: 200,
                headers: BTreeMap::from([(
                    "content-type".to_string(),
                    "text/event-stream".to_string(),
                )]),
                response_observation: None,
            },
        }));
        yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
            frame_type: StreamFrameType::Error,
            payload: StreamFramePayload::Error {
                error: ExecutionError {
                    kind: ExecutionErrorKind::Internal,
                    phase: ExecutionPhase::StreamRead,
                    message: "upstream returned 500 before the first body byte".to_string(),
                    upstream_status: Some(500),
                    retryable: true,
                    failover_recommended: true,
                },
            },
        }));
    }
    .boxed();
    let mut retry_scope = AiAttemptRetryScope::Provider;
    let response = execute_stream_from_frame_stream_with_retry_scope(
        &state,
        plan,
        &format!("trace-{request_id}"),
        &test_decision(),
        "claude_chat_stream",
        Some("claude_chat_stream_success".to_string()),
        Some(json!({
            "request_id": request_id,
            "candidate_id": format!("candidate-{request_id}"),
            "candidate_index": 0,
            "retry_index": 0,
            "provider_api_format": "claude:messages",
            "client_api_format": "claude:messages"
        })),
        crate::infrastructure::clock::current_unix_ms(),
        Instant::now(),
        RequestStageTrace::from_env(),
        true,
        frame_stream,
        false,
        None,
        Some(&mut retry_scope),
        None,
        None,
    )
    .await
    .expect("prefetch HTTP status execution should resolve");

    match response {
        Some(response) => AiAttemptExecutionOutcome::Responded(response),
        None => AiAttemptExecutionOutcome::Retry {
            scope: retry_scope,
            fallback_response: None,
        },
    }
}

#[test]
fn provider_error_inspection_detects_response_failed_at_every_chunk_boundary() {
    let body = concat!(
            "event: response.created\n",
            "data: {\"type\":\"response.created\",\"response\":{\"status\":\"in_progress\"}}\n\n",
            "event: response.failed\n",
            "data: {\"type\":\"response.failed\",\"response\":{\"status\":\"failed\",\"error\":{\"type\":\"invalid_request\",\"message\":\"cyber policy rejected the request\",\"code\":\"cyber_policy_violation\",\"param\":\"input\"}}}\n\n",
        )
        .as_bytes();

    for split in 1..body.len() {
        let mut inspection = ProviderStreamErrorInspection::default();
        let detected = inspection
            .observe(None, &body[..split])
            .or_else(|| inspection.observe(None, &body[split..]))
            .unwrap_or_else(|| panic!("response.failed was missed at byte split {split}"));

        assert_eq!(
            detected.pointer("/error/code"),
            Some(&json!("cyber_policy_violation")),
            "string provider code changed at byte split {split}"
        );
        assert_eq!(
            detected.pointer("/error/param"),
            Some(&json!("input")),
            "provider error fields changed at byte split {split}"
        );
    }

    let mut inspection = ProviderStreamErrorInspection::default();
    let mut detected = None;
    for byte in body.chunks(1) {
        if let Some(error_body) = inspection.observe(None, byte) {
            detected = Some(error_body);
            break;
        }
    }
    let detected = detected.expect("byte-wise response.failed stream should be detected");
    assert_eq!(
        detected.pointer("/error/code"),
        Some(&json!("cyber_policy_violation"))
    );
    assert_eq!(detected.pointer("/error/param"), Some(&json!("input")));
}

#[test]
fn provider_error_inspection_bounds_oversized_chunks_and_keeps_boundary_detection() {
    let error_event = concat!(
            "event: response.failed\n",
            "data: {\"type\":\"response.failed\",\"response\":{\"status\":\"failed\",\"error\":{\"code\":\"cyber_policy_violation\"}}}\n\n",
        )
        .as_bytes();

    let mut prefix_chunk = vec![b'x'; PROVIDER_STREAM_ERROR_INSPECTION_MAX_BYTES + 64];
    prefix_chunk[..error_event.len()].copy_from_slice(error_event);
    let mut inspection = ProviderStreamErrorInspection::default();
    let detected = inspection
        .observe(None, &prefix_chunk)
        .expect("error at the bounded chunk prefix should be detected");
    assert_eq!(
        detected.pointer("/error/code"),
        Some(&json!("cyber_policy_violation"))
    );

    let mut suffix_chunk = vec![b'x'; PROVIDER_STREAM_ERROR_INSPECTION_MAX_BYTES + 64];
    let suffix_start = suffix_chunk.len() - error_event.len();
    suffix_chunk[suffix_start..].copy_from_slice(error_event);
    let mut inspection = ProviderStreamErrorInspection::default();
    let detected = inspection
        .observe(None, &suffix_chunk)
        .expect("error at the bounded chunk suffix should be detected");
    assert_eq!(
        detected.pointer("/error/code"),
        Some(&json!("cyber_policy_violation"))
    );

    // The JSON payload is split across chunks. The previous rolling tail
    // must still be combined with the prefix of the oversized chunk.
    let split = b"event: response.failed\ndata: {".len();
    let mut inspection = ProviderStreamErrorInspection::default();
    assert!(inspection.observe(None, &error_event[..split]).is_none());
    let mut continuation = vec![b'x'; PROVIDER_STREAM_ERROR_INSPECTION_MAX_BYTES + 64];
    let continuation_len = error_event.len() - split;
    continuation[..continuation_len].copy_from_slice(&error_event[split..]);
    let detected = inspection
        .observe(None, &continuation)
        .expect("error split across an oversized chunk boundary should be detected");
    assert_eq!(
        detected.pointer("/error/code"),
        Some(&json!("cyber_policy_violation"))
    );
}

#[tokio::test]
async fn prefetched_codex_cyber_policy_violation_stops_failover_by_default() {
    let response = execute_prefetched_codex_cyber_policy_failure(false)
        .await
        .expect("default Codex cyber policy handling should return the provider error");

    assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn prefetched_codex_cyber_policy_violation_retries_when_routing_strategy_is_enabled() {
    assert!(
        execute_prefetched_codex_cyber_policy_failure(true)
            .await
            .is_none(),
        "enabling cyber failover should retry the next candidate"
    );
}

#[tokio::test]
async fn prefetched_transport_failure_retries_by_default() {
    assert!(matches!(
        execute_prefetched_transport_failure(false).await,
        AiAttemptExecutionOutcome::Retry {
            scope: AiAttemptRetryScope::Candidate,
            fallback_response: None,
        }
    ));
}

#[tokio::test]
async fn prefetched_transport_failure_can_stop_without_matching_http_status_rules() {
    let AiAttemptExecutionOutcome::Responded(response) =
        execute_prefetched_transport_failure(true).await
    else {
        panic!("transport stop policy should return a local response");
    };
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn prefetched_http_error_frame_honors_continue_status_codes() {
    assert!(matches!(
        execute_prefetched_http_status_failure(true).await,
        AiAttemptExecutionOutcome::Retry { .. }
    ));
}

#[tokio::test]
async fn prefetched_http_error_frame_honors_stop_status_codes() {
    let AiAttemptExecutionOutcome::Responded(response) =
        execute_prefetched_http_status_failure(false).await
    else {
        panic!("HTTP stop policy should return the upstream error");
    };
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn malformed_antigravity_function_call_streams_thought_then_fails_in_band() {
    let request_id = "req-antigravity-malformed-function-call";
    let plan = antigravity_gemini_stream_plan(request_id);
    let provider_catalog = provider_catalog_for_plan(
        &plan,
        Some(json!({
            "failover_rules": {
                "continue_status_codes": [502]
            }
        })),
    );
    let data_state = crate::data::GatewayDataState::with_provider_transport_reader_for_tests(
        Arc::new(provider_catalog),
        "development-key",
    );
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(data_state);
    let frame_stream = stream! {
            yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
                frame_type: StreamFrameType::Headers,
                payload: StreamFramePayload::Headers {
                    status_code: 200,
                    headers: BTreeMap::from([(
                        "content-type".to_string(),
                        "text/event-stream".to_string(),
                    )]),
                    response_observation: None,
                },
            }));
            for chunk in [
                r#"data: {"response":{"candidates":[{"content":{"role":"model","parts":[{"thought":true,"text":"Validating the document."}]} }],"modelVersion":"gemini-3.7-flash-tiered"}}

"#,
                r#"data: {"response":{"candidates":[{"content":{"role":"model","parts":[{"thoughtSignature":"signature","text":""}]},"finishReason":"MALFORMED_FUNCTION_CALL","finishMessage":"Malformed function call: Function call is empty - no input to parse."}],"modelVersion":"gemini-3.7-flash-tiered"}}

"#,
            ] {
                yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
                    frame_type: StreamFrameType::Data,
                    payload: StreamFramePayload::Data {
                        chunk_b64: None,
                        text: Some(chunk.to_string()),
                    },
                }));
            }
            yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame::eof()));
        }
        .boxed();
    let mut retry_scope = AiAttemptRetryScope::Provider;

    let response = execute_stream_from_frame_stream_with_retry_scope(
        &state,
        plan,
        "trace-antigravity-malformed-function-call",
        &test_decision(),
        OPENAI_RESPONSES_STREAM_PLAN_KIND,
        Some("openai_responses_stream_success".to_string()),
        Some(json!({
            "request_id": request_id,
            "candidate_id": format!("candidate-{request_id}"),
            "candidate_index": 0,
            "retry_index": 0,
            "provider_api_format": "gemini:generate_content",
            "client_api_format": "openai:responses",
            "needs_conversion": true
        })),
        crate::infrastructure::clock::current_unix_ms(),
        Instant::now(),
        RequestStageTrace::from_env(),
        true,
        frame_stream,
        false,
        None,
        Some(&mut retry_scope),
        None,
        None,
    )
    .await
    .expect("malformed Antigravity stream should return a client stream")
    .expect("the first reasoning delta should commit the selected candidate");

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    let body = String::from_utf8(body.to_vec()).expect("response body should be utf8");
    assert!(
        body.contains("event: response.reasoning_text.delta\n"),
        "{body}"
    );
    assert!(
        !body.contains("event: response.reasoning_summary_text.delta\n"),
        "{body}"
    );
    assert!(
        body.contains("\"delta\":\"Validating the document.\""),
        "{body}"
    );
    assert!(body.contains("event: response.failed\n"), "{body}");
    assert!(
        body.contains("\"code\":\"MALFORMED_FUNCTION_CALL\""),
        "{body}"
    );
    assert!(
        body.contains(
            "\"message\":\"Malformed function call: Function call is empty - no input to parse.\""
        ),
        "{body}"
    );
    assert!(!body.contains("unsupported_finish_reason"), "{body}");
    assert_eq!(retry_scope, AiAttemptRetryScope::Provider);
}
