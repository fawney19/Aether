use super::*;

async fn execute_native_anthropic_prefetch_stream(
    request_id: &str,
    chunks: Vec<String>,
) -> AiAttemptExecutionOutcome<axum::http::Response<Body>> {
    execute_native_anthropic_prefetch_stream_with_terminal_error(request_id, chunks, None).await
}

async fn execute_native_anthropic_prefetch_stream_with_terminal_error(
    request_id: &str,
    chunks: Vec<String>,
    terminal_error: Option<String>,
) -> AiAttemptExecutionOutcome<axum::http::Response<Body>> {
    let plan = native_anthropic_stream_plan(request_id);
    let provider_catalog = provider_catalog_for_plan(&plan, None);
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
        for chunk in chunks {
            yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
                frame_type: StreamFrameType::Data,
                payload: StreamFramePayload::Data {
                    chunk_b64: None,
                    text: Some(chunk),
                },
            }));
        }
        if let Some(error) = terminal_error {
            yield Err::<Bytes, std::io::Error>(std::io::Error::other(error));
        } else {
            yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame::eof()));
        }
    }
    .boxed();

    let mut retry_scope = AiAttemptRetryScope::Candidate;
    let mut fallback_response = None;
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
        Some(&mut fallback_response),
        None,
    )
    .await
    .expect("native Anthropic stream execution should succeed");
    match response {
        Some(response) => AiAttemptExecutionOutcome::Responded(response),
        None => AiAttemptExecutionOutcome::Retry {
            scope: retry_scope,
            fallback_response,
        },
    }
}

#[test]
fn native_anthropic_event_stream_uses_bounded_precommit() {
    assert!(!should_skip_direct_finalize_prefetch(
        Some("claude_cli_sync_finalize"),
        Some("text/event-stream"),
        "claude:messages",
        "claude:messages",
        false,
        false,
        false,
    ));
}

#[test]
fn native_anthropic_terminal_error_uses_anthropic_sse_shape() {
    let plan = native_anthropic_stream_plan("anthropic-terminal-error-shape");
    let failure = build_stream_failure_report(
        "execution_runtime_stream_read_error",
        "upstream disconnected",
        502,
    );

    let event = encode_terminal_sse_error_event_for_plan(&plan, &failure)
        .expect("terminal event should encode");
    let event = String::from_utf8(event.to_vec()).expect("event should be utf8");

    assert!(event.starts_with("event: error\ndata: "));
    assert!(event.contains("\"type\":\"error\""));
    assert!(event.contains("\"type\":\"api_error\""));
    assert!(event.contains("Upstream response stream failed"));
    assert!(!event.contains("upstream disconnected"));
    assert!(!event.contains("[DONE]"));
}

#[tokio::test]
async fn native_anthropic_error_before_semantic_event_allows_failover() {
    let unknown = "event: future_event\ndata: {\"type\":\"future_event\",\"value\":1}\n\n";
    let upstream_error = "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n";
    let outcome = execute_native_anthropic_prefetch_stream(
        "req-anthropic-precommit-error",
        vec![unknown.to_string(), upstream_error.to_string()],
    )
    .await;

    let AiAttemptExecutionOutcome::Retry {
        scope,
        fallback_response: Some(fallback_response),
    } = outcome
    else {
        panic!("precommit 529 should retry with the upstream response preserved")
    };
    assert_eq!(scope, AiAttemptRetryScope::Provider);
    assert_eq!(fallback_response.status(), StatusCode::OK);
    let fallback_body = to_bytes(fallback_response.into_body(), usize::MAX)
        .await
        .expect("fallback response body should read");
    assert_eq!(
        fallback_body.as_ref(),
        format!("{unknown}{upstream_error}").as_bytes()
    );
}

#[tokio::test]
async fn native_anthropic_eof_before_semantic_event_allows_failover() {
    let outcome = execute_native_anthropic_prefetch_stream(
        "req-anthropic-precommit-eof",
        vec![": ping\n\n".to_string()],
    )
    .await;

    let AiAttemptExecutionOutcome::Retry {
        scope,
        fallback_response,
    } = outcome
    else {
        panic!("EOF before the first semantic event should retry another endpoint")
    };
    assert_eq!(scope, AiAttemptRetryScope::Endpoint);
    assert!(fallback_response.is_none());
}

#[tokio::test]
async fn native_anthropic_auth_error_moves_to_the_next_credential() {
    let upstream_error = concat!(
            "event: error\n",
            "data: {\"type\":\"error\",\"error\":{\"type\":\"authentication_error\",\"message\":\"invalid credential\"}}\n\n",
        );
    let outcome = execute_native_anthropic_prefetch_stream(
        "req-anthropic-precommit-auth-error",
        vec![upstream_error.to_string()],
    )
    .await;

    let AiAttemptExecutionOutcome::Retry {
        scope,
        fallback_response: Some(fallback_response),
    } = outcome
    else {
        panic!("precommit authentication error should retry another credential")
    };
    assert_eq!(scope, AiAttemptRetryScope::Credential);
    let fallback_body = to_bytes(fallback_response.into_body(), usize::MAX)
        .await
        .expect("fallback response body should read");
    assert_eq!(fallback_body.as_ref(), upstream_error.as_bytes());
}

#[tokio::test]
async fn native_anthropic_semantic_event_commits_before_later_error() {
    let raw = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hello\"}}\n\n",
            "event: error\n",
            "data: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"late\"}}\n\n",
        );
    let outcome = execute_native_anthropic_prefetch_stream(
        "req-anthropic-postcommit-error",
        vec![raw.to_string()],
    )
    .await;
    let AiAttemptExecutionOutcome::Responded(response) = outcome else {
        panic!("a semantic event should commit the selected candidate")
    };
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");

    assert_eq!(body.as_ref(), raw.as_bytes());
}

#[tokio::test]
async fn native_anthropic_frame_error_after_commit_emits_anthropic_terminal_event() {
    let message_start = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hello\"}}\n\n",
        );
    let original_error = "upstream disconnected after message_start";
    let outcome = execute_native_anthropic_prefetch_stream_with_terminal_error(
        "req-anthropic-postcommit-frame-error",
        vec![message_start.to_string()],
        Some(original_error.to_string()),
    )
    .await;
    let AiAttemptExecutionOutcome::Responded(response) = outcome else {
        panic!("a semantic event should commit the selected candidate")
    };
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    let body = String::from_utf8(body.to_vec()).expect("body should be utf8");

    assert!(body.starts_with(message_start));
    assert!(body.contains("event: error\ndata: {\"type\":\"error\""));
    assert!(body.contains("\"type\":\"api_error\""));
    assert!(body.contains("Execution runtime stream protocol failed"));
    assert!(!body.contains(original_error));
    assert!(!body.contains("[DONE]"));
}

#[tokio::test]
async fn native_anthropic_eof_after_commit_emits_anthropic_terminal_event() {
    let message_start = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hello\"}}\n\n",
        );
    let outcome = execute_native_anthropic_prefetch_stream(
        "req-anthropic-postcommit-eof",
        vec![message_start.to_string()],
    )
    .await;
    let AiAttemptExecutionOutcome::Responded(response) = outcome else {
        panic!("a semantic event should commit the selected candidate")
    };
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    let body = String::from_utf8(body.to_vec()).expect("body should be utf8");

    assert!(body.starts_with(message_start));
    assert!(body.contains("event: error\ndata: {\"type\":\"error\""));
    assert!(body.contains("ended before message_stop"));
    assert!(!body.contains("[DONE]"));
}

#[tokio::test]
async fn native_anthropic_done_marker_does_not_replace_message_stop() {
    let message_start = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hello\"}}\n\n",
        );
    let done = "data: [DONE]\n\n";
    let outcome = execute_native_anthropic_prefetch_stream(
        "req-anthropic-done-without-message-stop",
        vec![message_start.to_string(), done.to_string()],
    )
    .await;
    let AiAttemptExecutionOutcome::Responded(response) = outcome else {
        panic!("text output should commit the selected candidate")
    };
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    let body = String::from_utf8(body.to_vec()).expect("body should be utf8");

    assert!(body.starts_with(message_start));
    assert!(body.contains(done));
    assert!(body.contains("event: error\ndata: {\"type\":\"error\""));
    assert!(body.contains("ended before message_stop"));
}

#[tokio::test]
async fn native_anthropic_hanging_tail_does_not_delay_body_eof_and_is_bounded() {
    let request_id = "req-anthropic-hanging-tail";
    let plan = native_anthropic_stream_plan(request_id);
    let provider_catalog = provider_catalog_for_plan(&plan, None);
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_usage_repository_for_tests(Arc::clone(
                &usage_repository,
            ))
            .with_provider_catalog_reader(Arc::new(provider_catalog))
            .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        )
        .with_usage_runtime_for_tests(UsageRuntimeConfig {
            enabled: true,
            ..UsageRuntimeConfig::default()
        });
    let message_start = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{}}\n\n",
    );
    let message_stop = "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
    let stream_dropped = Arc::new(AtomicBool::new(false));
    let drop_flag = StreamDropFlag(Arc::clone(&stream_dropped));
    let frame_stream = stream! {
        let _drop_flag = drop_flag;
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
                text: Some(message_start.to_string()),
            },
        }));
        yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
            frame_type: StreamFrameType::Data,
            payload: StreamFramePayload::Data {
                chunk_b64: None,
                text: Some(message_stop.to_string()),
            },
        }));
        std::future::pending::<()>().await;
    }
    .boxed();

    let response = execute_stream_from_frame_stream(
        &state,
        plan,
        "trace-anthropic-hanging-tail",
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
        false,
        frame_stream,
        None,
    )
    .await
    .expect("stream execution should succeed")
    .expect("stream execution should return a response");

    let body = tokio::time::timeout(
        Duration::from_secs(1),
        to_bytes(response.into_body(), usize::MAX),
    )
    .await
    .expect("client body EOF must not wait for the hanging producer tail")
    .expect("client body should read");
    assert_eq!(
        body.as_ref(),
        format!("{message_start}{message_stop}").as_bytes()
    );

    tokio::time::timeout(Duration::from_secs(1), async {
        while !stream_dropped.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("producer tail should be dropped after the bounded drain window");

    let stored_usage = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let usage = usage_repository
                .find_by_request_id(request_id)
                .await
                .expect("usage should read");
            if usage
                .as_ref()
                .is_some_and(|usage| usage.status == "completed")
            {
                break usage.expect("completed usage should exist");
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("bounded drain timeout should still settle usage successfully");
    assert_eq!(stored_usage.status_code, Some(200));
}

#[tokio::test]
async fn native_anthropic_unterminated_oversized_tail_respects_read_budget() {
    const TAIL_CHUNK_BYTES: usize = 4 * 1024 * 1024;

    let request_id = "req-anthropic-oversized-tail";
    let plan = native_anthropic_stream_plan(request_id);
    let provider_catalog = provider_catalog_for_plan(&plan, None);
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_usage_repository_for_tests(Arc::clone(
                &usage_repository,
            ))
            .with_provider_catalog_reader(Arc::new(provider_catalog))
            .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        )
        .with_usage_runtime_for_tests(UsageRuntimeConfig {
            enabled: true,
            ..UsageRuntimeConfig::default()
        });
    let message_start = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{}}\n\n",
    );
    let message_stop = "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
    let stream_dropped = Arc::new(AtomicBool::new(false));
    let drop_flag = StreamDropFlag(Arc::clone(&stream_dropped));
    let tail_chunks_polled = Arc::new(AtomicUsize::new(0));
    let tail_chunks_polled_for_stream = Arc::clone(&tail_chunks_polled);
    let tail_chunk = Bytes::from(vec![b'x'; TAIL_CHUNK_BYTES]);
    let tail_chunk_count = 32;
    let frame_stream = stream! {
        let _drop_flag = drop_flag;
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
                text: Some(message_start.to_string()),
            },
        }));
        yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
            frame_type: StreamFrameType::Data,
            payload: StreamFramePayload::Data {
                chunk_b64: None,
                text: Some(message_stop.to_string()),
            },
        }));
        for _ in 0..tail_chunk_count {
            tail_chunks_polled_for_stream.fetch_add(1, Ordering::SeqCst);
            yield Ok::<Bytes, std::io::Error>(tail_chunk.clone());
        }
        std::future::pending::<()>().await;
    }
    .boxed();

    let response = execute_stream_from_frame_stream(
        &state,
        plan,
        "trace-anthropic-oversized-tail",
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
        false,
        frame_stream,
        None,
    )
    .await
    .expect("stream execution should succeed")
    .expect("stream execution should return a response");

    let body = tokio::time::timeout(
        Duration::from_secs(1),
        to_bytes(response.into_body(), usize::MAX),
    )
    .await
    .expect("client body EOF must not wait for the oversized unterminated tail")
    .expect("client body should read");
    assert_eq!(
        body.as_ref(),
        format!("{message_start}{message_stop}").as_bytes()
    );

    tokio::time::timeout(Duration::from_secs(1), async {
        while !stream_dropped.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("oversized tail producer should be released by the read budget");
    assert!(
        tail_chunks_polled.load(Ordering::SeqCst) <= 1,
        "post-stop drain must retain at most one atomic upstream stream item"
    );

    let stored_usage = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let usage = usage_repository
                .find_by_request_id(request_id)
                .await
                .expect("usage should read");
            if usage
                .as_ref()
                .is_some_and(|usage| usage.status == "completed")
            {
                break usage.expect("completed usage should exist");
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("bounded oversized tail should still settle usage successfully");
    assert_eq!(stored_usage.status_code, Some(200));
}

#[tokio::test]
async fn native_anthropic_frame_error_after_message_stop_is_ignored() {
    let message_start = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{}}\n\n",
    );
    let message_stop = "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
    let outcome = execute_native_anthropic_prefetch_stream_with_terminal_error(
        "req-anthropic-error-after-message-stop",
        vec![message_start.to_string(), message_stop.to_string()],
        Some("connection reset after message_stop".to_string()),
    )
    .await;
    let AiAttemptExecutionOutcome::Responded(response) = outcome else {
        panic!("message_stop should keep the selected candidate committed")
    };
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");

    assert_eq!(
        body.as_ref(),
        format!("{message_start}{message_stop}").as_bytes()
    );
}

#[tokio::test]
async fn native_anthropic_same_chunk_stops_at_message_stop_record() {
    let message_start = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{}}\n\n",
    );
    let message_stop = "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
    let trailing_error = concat!(
            "event: error\n",
            "data: {\"type\":\"error\",\"error\":{\"type\":\"api_error\",\"message\":\"after stop\"}}\n\n",
        );
    let outcome = execute_native_anthropic_prefetch_stream(
        "req-anthropic-same-chunk-message-stop",
        vec![format!("{message_start}{message_stop}{trailing_error}")],
    )
    .await;
    let AiAttemptExecutionOutcome::Responded(response) = outcome else {
        panic!("message_stop should complete the selected candidate")
    };
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");

    assert_eq!(
        body.as_ref(),
        format!("{message_start}{message_stop}").as_bytes()
    );
}

#[tokio::test]
async fn direct_anthropic_stops_at_message_stop_and_ignores_teardown_error() {
    let message_start = Bytes::from_static(
        b"event: message_start\ndata: {\"type\":\"message_start\",\"message\":{}}\n\n",
    );
    let message_stop = "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
    let trailing_error = concat!(
            "event: error\n",
            "data: {\"type\":\"error\",\"error\":{\"type\":\"api_error\",\"message\":\"after stop\"}}\n\n",
        );
    let state = direct_anthropic_inline_state(
        "req-direct-anthropic-message-stop",
        vec![
            Ok(message_start.clone()),
            Ok(Bytes::from(format!("{message_stop}{trailing_error}"))),
            Err("connection reset after message_stop".to_string()),
        ],
    );

    let (first, state) = state
        .next_item()
        .await
        .expect("message_start should stream");
    assert_eq!(first.expect("message_start should succeed"), message_start);
    let (second, state) = state.next_item().await.expect("message_stop should stream");
    assert_eq!(
        second.expect("message_stop should succeed").as_ref(),
        message_stop.as_bytes()
    );
    assert!(state.next_item().await.is_none());
}

#[tokio::test]
async fn direct_anthropic_clean_eof_after_message_start_emits_one_error() {
    let message_start = Bytes::from_static(
        b"event: message_start\ndata: {\"type\":\"message_start\",\"message\":{}}\n\n",
    );
    let state = direct_anthropic_inline_state(
        "req-direct-anthropic-premature-eof",
        vec![Ok(message_start.clone())],
    );

    let (first, state) = state
        .next_item()
        .await
        .expect("message_start should stream");
    assert_eq!(first.expect("message_start should succeed"), message_start);
    let (error, mut state) = state
        .next_item()
        .await
        .expect("premature EOF should emit an Anthropic error event");
    let error = String::from_utf8(error.expect("error event should succeed").to_vec())
        .expect("error event should be utf8");
    assert!(error.starts_with("event: error\ndata: "));
    assert!(error.contains("ended before message_stop"));
    discard_direct_test_finalizer(&mut state);
}

#[tokio::test]
async fn direct_anthropic_provider_error_is_not_duplicated() {
    let message_start = Bytes::from_static(
        b"event: message_start\ndata: {\"type\":\"message_start\",\"message\":{}}\n\n",
    );
    let provider_error = Bytes::from_static(
            b"event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"busy\"}}\n\n",
        );
    let state = direct_anthropic_inline_state(
        "req-direct-anthropic-provider-error",
        vec![Ok(message_start.clone()), Ok(provider_error.clone())],
    );

    let (first, state) = state
        .next_item()
        .await
        .expect("message_start should stream");
    assert_eq!(first.expect("message_start should succeed"), message_start);
    let (second, state) = state
        .next_item()
        .await
        .expect("provider error should stream");
    assert_eq!(
        second.expect("provider error should succeed"),
        provider_error
    );
    assert!(state.terminal_error_sent);
    assert!(state.next_item().await.is_none());
}

#[test]
fn postcommit_anthropic_errors_use_the_precommit_status_taxonomy() {
    for (error_type, expected_status) in [
        ("request_too_large", 413),
        ("overloaded_error", 529),
        ("api_error", 500),
    ] {
        let body = json!({
            "type": "error",
            "error": { "type": error_type, "message": "upstream failure" }
        });
        assert_eq!(
            resolve_provider_stream_error_status_code("claude:messages", 200, &body),
            expected_status,
        );
    }
}

#[tokio::test]
async fn native_anthropic_unknown_event_is_replayed_byte_for_byte() {
    let unknown = "event: future_event\ndata: {\"type\":\"future_event\",\"value\":1}\n\n";
    let message_start = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{}}\n\n",
    );
    let message_stop = "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
    let expected = format!("{unknown}{message_start}{message_stop}");
    let outcome = execute_native_anthropic_prefetch_stream(
        "req-anthropic-unknown-replay",
        vec![
            unknown.to_string(),
            message_start.to_string(),
            message_stop.to_string(),
        ],
    )
    .await;
    let AiAttemptExecutionOutcome::Responded(response) = outcome else {
        panic!("unknown event should not terminate the stream")
    };
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");

    assert_eq!(body.as_ref(), expected.as_bytes());
}
