use super::*;

#[tokio::test]
async fn execute_stream_from_frame_stream_does_not_finalize_rewritten_tool_call_after_midstream_error(
) {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = AppState::new()
        .expect("app state should build")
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
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-responses-tool-midstream-error".into(),
        candidate_id: Some("cand-responses-tool-midstream-error".into()),
        provider_name: Some("openai".into()),
        provider_id: "provider-openai-responses".into(),
        endpoint_id: "endpoint-openai-responses".into(),
        key_id: "key-openai-responses".into(),
        method: "POST".into(),
        url: "https://api.openai.com/v1/responses".into(),
        headers: BTreeMap::from([
            ("content-type".into(), "application/json".into()),
            ("accept".into(), "text/event-stream".into()),
        ]),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "gpt-5.5",
            "input": [],
            "stream": true
        })),
        stream: true,
        client_api_format: "claude:messages".into(),
        provider_api_format: "openai:responses".into(),
        model_name: Some("gpt-5.5".into()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let upstream_chunk = concat!(
            "event: response.created\n",
            "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_midstream_error\",\"model\":\"gpt-5.5\",\"status\":\"in_progress\"}}\n\n",
            "event: response.output_item.added\n",
            "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_1\",\"name\":\"lookup\",\"arguments\":\"\",\"status\":\"in_progress\"}}\n\n",
            "event: response.function_call_arguments.delta\n",
            "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":0,\"item_id\":\"fc_1\",\"call_id\":\"call_1\",\"delta\":\"{\\\"query\\\":\\\"abc\"}\n\n"
        );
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
                    text: Some(upstream_chunk.to_string()),
                },
            }));
            yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
                frame_type: StreamFrameType::Error,
                payload: StreamFramePayload::Error {
                    error: ExecutionError {
                        kind: ExecutionErrorKind::Internal,
                        phase: ExecutionPhase::StreamRead,
                        message: "error reading a body from connection: stream error received: unexpected internal error encountered".to_string(),
                        upstream_status: Some(200),
                        retryable: false,
                        failover_recommended: false,
                    },
                },
            }));
        }
        .boxed();

    let response = execute_stream_from_frame_stream(
        &state,
        plan,
        "trace-responses-tool-midstream-error",
        &test_decision(),
        "openai_responses_stream",
        Some("openai_responses_stream_success".to_string()),
        Some(json!({
            "request_id": "req-responses-tool-midstream-error",
            "candidate_id": "cand-responses-tool-midstream-error",
            "candidate_index": 0,
            "retry_index": 0,
            "provider_api_format": "openai:responses",
            "client_api_format": "claude:messages",
            "needs_conversion": true,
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
    .expect("execution should return a client response");

    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    let body_text = String::from_utf8(body.to_vec()).expect("body should be utf8");
    assert!(body_text.contains("event: content_block_start"));
    assert!(body_text.contains("event: content_block_delta"));
    assert!(body_text.contains("\"type\":\"tool_use\""));
    assert!(!body_text.contains("event: content_block_stop"));
    assert!(!body_text.contains("event: message_delta"));
    assert!(!body_text.contains("event: message_stop"));
    assert!(!body_text.contains("\"stop_reason\":\"tool_use\""));
    assert!(body_text.contains("\"error\""));
    assert!(body_text.contains("Execution runtime stream failed"));
    assert!(!body_text.contains("unexpected internal error encountered"));
    assert!(body_text.contains("data: [DONE]"));

    let candidates = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let candidates = request_candidate_repository
                .list_by_request_id("req-responses-tool-midstream-error")
                .await
                .expect("request candidates should read");
            if candidates
                .first()
                .is_some_and(|candidate| candidate.status == RequestCandidateStatus::Failed)
            {
                break candidates;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("candidate should be marked failed");
    assert_eq!(candidates[0].status_code, Some(200));
    assert_eq!(candidates[0].error_type.as_deref(), Some("internal"));
}

#[tokio::test]
async fn openai_image_stream_ignores_plan_total_timeout() {
    let state = AppState::new().expect("app state should build");
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-image-stream-timeout".into(),
        candidate_id: Some("cand-image-stream-timeout".into()),
        provider_name: Some("codex".into()),
        provider_id: "prov-1".into(),
        endpoint_id: "ep-1".into(),
        key_id: "key-1".into(),
        method: "POST".into(),
        url: "https://chatgpt.com/backend-api/codex/responses".into(),
        headers: BTreeMap::from([
            ("content-type".into(), "application/json".into()),
            ("accept".into(), "text/event-stream".into()),
        ]),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "gpt-image-1",
            "prompt": "hello",
            "stream": true
        })),
        stream: true,
        client_api_format: "openai:image".into(),
        provider_api_format: "openai:image".into(),
        model_name: Some("gpt-image-1".into()),
        proxy: None,
        transport_profile: None,
        timeouts: Some(ExecutionTimeouts {
            total_ms: Some(25),
            ..ExecutionTimeouts::default()
        }),
    };
    let decision = GatewayControlDecision::synthetic(
        "/v1/images/generations",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("image".to_string()),
        Some("openai:image".to_string()),
    )
    .with_execution_runtime_candidate(true);
    let frame_stream = stream! {
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(
                b"{\"type\":\"headers\",\"payload\":{\"kind\":\"headers\",\"status_code\":200,\"headers\":{\"content-type\":\"text/event-stream\"}}}\n",
            ));
            std::future::pending::<()>().await;
        }
        .boxed();

    let response = execute_stream_from_frame_stream(
        &state,
        plan,
        "trace-image-stream-timeout",
        &decision,
        "openai_image_stream",
        None,
        Some(json!({
            "provider_api_format": "openai:image",
            "client_api_format": "openai:image",
            "image_request": {
                "operation": "generate"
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
    .expect("execution should return a client response");

    let mut body_stream = response.into_body().into_data_stream();
    let next_chunk = tokio::time::timeout(Duration::from_millis(100), body_stream.next()).await;
    assert!(
            next_chunk.is_err(),
            "stream total_ms must not synthesize a keepalive, image failure, or close the response body"
        );
}

#[tokio::test]
async fn execute_stream_from_frame_stream_treats_windsurf_connect_trailer_error_as_failure() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = AppState::new()
        .expect("app state should build")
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
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-windsurf-connect-error".into(),
        candidate_id: Some("cand-windsurf-connect-error".into()),
        provider_name: Some("windsurf".into()),
        provider_id: "provider-windsurf".into(),
        endpoint_id: "endpoint-windsurf-chat".into(),
        key_id: "key-windsurf".into(),
        method: "POST".into(),
        url:
            "https://server.codeium.com/exa.api_server_pb.ApiServerService/GetChatMessage?beta=true"
                .into(),
        headers: BTreeMap::from([
            ("content-type".into(), "application/connect+json".into()),
            ("accept".into(), "application/connect+json".into()),
        ]),
        content_type: Some("application/connect+json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "claude-sonnet-4",
            "messages": [],
            "stream": true
        })),
        stream: true,
        client_api_format: "claude:messages".into(),
        provider_api_format: "openai:chat".into(),
        model_name: Some("claude-sonnet-4".into()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let state = state.with_data_state_for_tests(
        crate::data::GatewayDataState::with_request_candidate_and_usage_repository_for_tests(
            Arc::clone(&request_candidate_repository),
            Arc::clone(&usage_repository),
        )
        .with_provider_catalog_reader(Arc::new(provider_catalog_stop_429_for_plan(&plan)))
        .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
    );
    let trailer_error = connect_json_frame(
        2,
        br#"{"error":{"code":"resource_exhausted","message":"an internal error occurred"}}"#,
    );
    let trailer_error_b64 = base64::engine::general_purpose::STANDARD.encode(trailer_error);
    let frame = format!(
            "{{\"type\":\"data\",\"payload\":{{\"kind\":\"data\",\"chunk_b64\":\"{trailer_error_b64}\"}}}}\n"
        );
    let frame_stream = stream! {
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(
                b"{\"type\":\"headers\",\"payload\":{\"kind\":\"headers\",\"status_code\":200,\"headers\":{\"content-type\":\"application/connect+json\"}}}\n",
            ));
            yield Ok::<Bytes, std::io::Error>(Bytes::from(frame));
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(
                b"{\"type\":\"eof\",\"payload\":{\"kind\":\"eof\"}}\n",
            ));
        }
        .boxed();

    let response = execute_stream_from_frame_stream(
        &state,
        plan,
        "trace-windsurf-connect-error",
        &test_decision(),
        "claude_chat_stream",
        Some("claude_chat_stream_success".to_string()),
        Some(json!({
            "request_id": "req-windsurf-connect-error",
            "candidate_id": "cand-windsurf-connect-error",
            "candidate_index": 0,
            "retry_index": 0,
            "provider_api_format": "openai:chat",
            "client_api_format": "claude:messages",
            "needs_conversion": true,
            "has_envelope": true,
            "envelope_name": "windsurf:GetChatMessage"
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
    .expect("execution should return a client response");

    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    let body_json: Value =
        serde_json::from_slice(&body).expect("response body should decode as json");
    assert_eq!(status.as_u16(), 429);
    assert_eq!(body_json["type"], json!("error"));
    assert_eq!(body_json["error"]["type"], json!("rate_limit_error"));
    assert_eq!(body_json["error"]["code"], json!("resource_exhausted"));
    assert_eq!(
        body_json["error"]["message"],
        json!("an internal error occurred")
    );

    let candidates = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let candidates = request_candidate_repository
                .list_by_request_id("req-windsurf-connect-error")
                .await
                .expect("request candidates should read");
            if candidates
                .first()
                .is_some_and(|candidate| candidate.status == RequestCandidateStatus::Failed)
            {
                break candidates;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("candidate should be marked failed");
    assert_eq!(candidates[0].status_code, Some(429));
    assert_eq!(
        candidates[0].error_type.as_deref(),
        Some("resource_exhausted")
    );
}

#[tokio::test]
async fn execute_stream_from_frame_stream_decodes_non_success_windsurf_connect_error_body() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = AppState::new()
        .expect("app state should build")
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
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-windsurf-connect-429".into(),
        candidate_id: Some("cand-windsurf-connect-429".into()),
        provider_name: Some("windsurf".into()),
        provider_id: "provider-windsurf".into(),
        endpoint_id: "endpoint-windsurf-chat".into(),
        key_id: "key-windsurf".into(),
        method: "POST".into(),
        url:
            "https://server.codeium.com/exa.api_server_pb.ApiServerService/GetChatMessage?beta=true"
                .into(),
        headers: BTreeMap::from([
            ("content-type".into(), "application/connect+json".into()),
            ("accept".into(), "application/connect+json".into()),
        ]),
        content_type: Some("application/connect+json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "claude-sonnet-4",
            "messages": [],
            "stream": true
        })),
        stream: true,
        client_api_format: "claude:messages".into(),
        provider_api_format: "openai:chat".into(),
        model_name: Some("claude-sonnet-4".into()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let state = state.with_data_state_for_tests(
        crate::data::GatewayDataState::with_request_candidate_and_usage_repository_for_tests(
            Arc::clone(&request_candidate_repository),
            Arc::clone(&usage_repository),
        )
        .with_provider_catalog_reader(Arc::new(provider_catalog_stop_429_for_plan(&plan)))
        .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
    );
    let connect_error = connect_json_frame(
        2,
        br#"{"error":{"code":"resource_exhausted","message":"quota exhausted"}}"#,
    );
    let connect_error_b64 = base64::engine::general_purpose::STANDARD.encode(connect_error);
    let frame_stream = stream! {
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(
                b"{\"type\":\"headers\",\"payload\":{\"kind\":\"headers\",\"status_code\":429,\"headers\":{\"content-type\":\"application/connect+json\"}}}\n",
            ));
            yield Ok::<Bytes, std::io::Error>(Bytes::from(format!(
                "{{\"type\":\"data\",\"payload\":{{\"kind\":\"data\",\"chunk_b64\":\"{connect_error_b64}\"}}}}\n"
            )));
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(
                b"{\"type\":\"eof\",\"payload\":{\"kind\":\"eof\"}}\n",
            ));
        }
        .boxed();

    let response = execute_stream_from_frame_stream(
        &state,
        plan,
        "trace-windsurf-connect-429",
        &test_decision(),
        "claude_chat_stream",
        Some("claude_chat_stream_success".to_string()),
        Some(json!({
            "request_id": "req-windsurf-connect-429",
            "candidate_id": "cand-windsurf-connect-429",
            "candidate_index": 0,
            "retry_index": 0,
            "provider_api_format": "openai:chat",
            "client_api_format": "claude:messages",
            "needs_conversion": true,
            "has_envelope": true,
            "envelope_name": "windsurf:GetChatMessage"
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
    .expect("execution should return a client response");

    assert_eq!(response.status().as_u16(), 429);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    let body_json: Value =
        serde_json::from_slice(&body).expect("response body should decode as json");
    assert_eq!(body_json["type"], json!("error"));
    assert_eq!(body_json["error"]["type"], json!("rate_limit_error"));
    assert_eq!(body_json["error"]["code"], json!("resource_exhausted"));
    assert_eq!(body_json["error"]["message"], json!("quota exhausted"));

    let record = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Some(usage) = usage_repository
                .find_by_request_id("req-windsurf-connect-429")
                .await
                .expect("usage should read")
                .filter(|usage| usage.status == "failed")
            {
                break usage;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("usage should be written");
    assert_eq!(record.status_code, Some(429));
    assert!(record.response_body.is_none());
    assert!(record.response_body_ref.is_none());
    assert!(record.client_response_body.is_none());
    assert!(record.client_response_body_ref.is_none());
}

#[tokio::test]
async fn execute_stream_from_frame_stream_honors_client_disconnect_policy() {
    for cancel_on_client_disconnect in [false, true] {
        let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
        let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
        let state = AppState::new()
            .expect("app state should build")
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
        let plan = ExecutionPlan {
            target: Default::default(),
            request_id: "req-client-drop-cancels-upstream".into(),
            candidate_id: Some("cand-client-drop-cancels-upstream".into()),
            provider_name: Some("openai".into()),
            provider_id: "prov-1".into(),
            endpoint_id: "ep-1".into(),
            key_id: "key-1".into(),
            method: "POST".into(),
            url: "https://example.com/v1/chat/completions".into(),
            headers: BTreeMap::from([
                ("content-type".into(), "application/json".into()),
                ("accept".into(), "text/event-stream".into()),
            ]),
            content_type: Some("application/json".into()),
            content_encoding: None,
            body: RequestBody::from_json(json!({
                "model": "gpt-5.4",
                "messages": [],
                "stream": true
            })),
            stream: true,
            client_api_format: "openai:chat".into(),
            provider_api_format: "openai:chat".into(),
            model_name: Some("gpt-5.4".into()),
            proxy: None,
            transport_profile: None,
            timeouts: None,
        };
        let release_terminal = Arc::new(Notify::new());
        let terminal_frame_drained = Arc::new(Notify::new());
        let release_terminal_for_stream = Arc::clone(&release_terminal);
        let terminal_frame_drained_for_stream = Arc::clone(&terminal_frame_drained);
        let frame_stream = stream! {
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(
                b"{\"type\":\"headers\",\"payload\":{\"kind\":\"headers\",\"status_code\":200,\"headers\":{\"content-type\":\"text/event-stream\"}}}\n",
            ));
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(
                b"{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"data: {\\\"id\\\":\\\"first\\\",\\\"choices\\\":[{\\\"index\\\":0,\\\"delta\\\":{\\\"content\\\":\\\"hello\\\"}}]}\\n\\n\"}}\n",
            ));
            release_terminal_for_stream.notified().await;
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(
                b"{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"data: {\\\"id\\\":\\\"terminal\\\",\\\"object\\\":\\\"chat.completion.chunk\\\",\\\"model\\\":\\\"gpt-5.4\\\",\\\"choices\\\":[{\\\"index\\\":0,\\\"delta\\\":{},\\\"finish_reason\\\":\\\"stop\\\"}],\\\"usage\\\":{\\\"prompt_tokens\\\":7,\\\"completion_tokens\\\":11,\\\"total_tokens\\\":18}}\\n\\ndata: [DONE]\\n\\n\"}}\n",
            ));
            terminal_frame_drained_for_stream.notify_one();
        }
        .boxed();

        let response = crate::execution::lifecycle::run_request(async move {
            crate::execution::lifecycle::configure_client_disconnect(
                aether_scheduling_routing::RoutingExecutionPolicy {
                    cancel_on_client_disconnect,
                    ..Default::default()
                },
            );
            execute_stream_from_frame_stream(
                &state,
                plan,
                "trace-client-drop-cancels-upstream",
                &test_decision(),
                "openai_chat_stream",
                None,
                Some(json!({
                    "request_id": "req-client-drop-cancels-upstream",
                    "candidate_id": "cand-client-drop-cancels-upstream",
                    "candidate_index": 0,
                    "retry_index": 0,
                    "provider_api_format": "openai:chat",
                    "client_api_format": "openai:chat"
                })),
                crate::infrastructure::clock::current_unix_ms(),
                Instant::now(),
                RequestStageTrace::from_env(),
                true,
                frame_stream,
                None,
            )
            .await
            .map(|response| response.expect("execution should return a client response"))
        })
        .await
        .expect("execution should succeed");

        let mut body_stream = response.into_body().into_data_stream();
        let first = tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                let chunk = body_stream
                    .next()
                    .await
                    .expect("body should yield first chunk")
                    .expect("first chunk should be ok");
                if chunk.as_ref() != b": aether-keepalive\n\n" {
                    break chunk;
                }
            }
        })
        .await
        .expect("first business chunk should arrive");
        assert_eq!(
            first.as_ref(),
            b"data: {\"id\":\"first\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"}}]}\n\n"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
        drop(body_stream);
        if !cancel_on_client_disconnect {
            release_terminal.notify_one();
        }
        let expected_candidate_status = if cancel_on_client_disconnect {
            RequestCandidateStatus::Cancelled
        } else {
            RequestCandidateStatus::Success
        };
        let expected_usage_status = if cancel_on_client_disconnect {
            "cancelled"
        } else {
            "completed"
        };
        let candidates = tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                let candidates = request_candidate_repository
                    .list_by_request_id("req-client-drop-cancels-upstream")
                    .await
                    .expect("request candidates should read");
                if candidates
                    .first()
                    .is_some_and(|candidate| candidate.status == expected_candidate_status)
                {
                    break candidates;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("candidate should be marked cancelled");
        assert_eq!(
            candidates[0].status_code,
            Some(if cancel_on_client_disconnect {
                499
            } else {
                200
            })
        );
        assert_eq!(
            candidates[0].error_type.as_deref(),
            cancel_on_client_disconnect.then_some("downstream_disconnect")
        );

        let stored_usage = tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                let usage = usage_repository
                    .find_by_request_id("req-client-drop-cancels-upstream")
                    .await
                    .expect("usage should read");
                if usage
                    .as_ref()
                    .is_some_and(|usage| usage.status == expected_usage_status)
                {
                    break usage.expect("cancelled usage should exist");
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("usage should be marked cancelled");
        if !cancel_on_client_disconnect {
            assert_ne!(stored_usage.billing_status, "void");
            assert_eq!(stored_usage.status_code, Some(200));
            assert_eq!(stored_usage.input_tokens, 7);
            assert_eq!(stored_usage.output_tokens, 11);
            assert_eq!(stored_usage.total_tokens, 18);
            continue;
        }
        assert_eq!(stored_usage.billing_status, "void");
        assert_eq!(stored_usage.status_code, Some(499));
        assert_eq!(stored_usage.input_tokens, 0);
        assert_eq!(stored_usage.output_tokens, 0);
        assert_eq!(stored_usage.total_tokens, 0);
        let first_byte_time_ms = stored_usage
            .first_byte_time_ms
            .expect("cancelled stream should retain first byte time");
        let response_time_ms = stored_usage
            .response_time_ms
            .expect("cancelled stream should record terminal duration");
        assert!(
            response_time_ms > first_byte_time_ms,
            "terminal duration should include time after the first byte"
        );

        release_terminal.notify_one();
        assert!(
            tokio::time::timeout(
                Duration::from_millis(100),
                terminal_frame_drained.notified()
            )
            .await
            .is_err(),
            "upstream frame stream should stop when the client disconnects"
        );
    }
}

#[tokio::test]
async fn split_done_then_downstream_close_is_recorded_success() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = AppState::new()
        .expect("app state should build")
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
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-split-done-close-success".into(),
        candidate_id: Some("cand-split-done-close-success".into()),
        provider_name: Some("openai".into()),
        provider_id: "prov-1".into(),
        endpoint_id: "ep-1".into(),
        key_id: "key-1".into(),
        method: "POST".into(),
        url: "https://example.com/v1/chat/completions".into(),
        headers: BTreeMap::from([
            ("content-type".into(), "application/json".into()),
            ("accept".into(), "text/event-stream".into()),
        ]),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "gpt-5.4",
            "messages": [],
            "stream": true
        })),
        stream: true,
        client_api_format: "openai:chat".into(),
        provider_api_format: "openai:chat".into(),
        model_name: Some("gpt-5.4".into()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let release_eof = Arc::new(Notify::new());
    let release_eof_for_stream = Arc::clone(&release_eof);
    let frame_stream = stream! {
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(
                b"{\"type\":\"headers\",\"payload\":{\"kind\":\"headers\",\"status_code\":200,\"headers\":{\"content-type\":\"text/event-stream\"}}}\n",
            ));
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(
                b"{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"data: {\\\"id\\\":\\\"first\\\",\\\"object\\\":\\\"chat.completion.chunk\\\",\\\"model\\\":\\\"gpt-5.4\\\",\\\"choices\\\":[{\\\"index\\\":0,\\\"delta\\\":{\\\"content\\\":\\\"hi\\\"},\\\"finish_reason\\\":null}]}\\n\\n\"}}\n",
            ));
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(
                b"{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"data: {\\\"id\\\":\\\"terminal\\\",\\\"object\\\":\\\"chat.completion.chunk\\\",\\\"model\\\":\\\"gpt-5.4\\\",\\\"choices\\\":[{\\\"index\\\":0,\\\"delta\\\":{},\\\"finish_reason\\\":\\\"stop\\\"}],\\\"usage\\\":{\\\"prompt_tokens\\\":7,\\\"completion_tokens\\\":11,\\\"total_tokens\\\":18}}\\n\\n\"}}\n",
            ));
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(
                b"{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"data: [DO\"}}\n",
            ));
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(
                b"{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"NE]\\n\\n\"}}\n",
            ));
            release_eof_for_stream.notified().await;
        }
        .boxed();

    let response = execute_stream_from_frame_stream(
        &state,
        plan,
        "trace-split-done-close-success",
        &test_decision(),
        "openai_chat_stream",
        None,
        Some(json!({
            "request_id": "req-split-done-close-success",
            "candidate_id": "cand-split-done-close-success",
            "candidate_index": 0,
            "retry_index": 0,
            "provider_api_format": "openai:chat",
            "client_api_format": "openai:chat"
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
    .expect("execution should return a client response");

    let mut body_stream = response.into_body().into_data_stream();
    let mut body = Vec::new();
    tokio::time::timeout(Duration::from_secs(1), async {
        while !String::from_utf8_lossy(&body).contains("data: [DONE]") {
            let chunk = body_stream
                .next()
                .await
                .expect("body should yield until done")
                .expect("chunk should be ok");
            body.extend_from_slice(&chunk);
        }
    })
    .await
    .expect("final DONE should arrive");
    drop(body_stream);
    release_eof.notify_one();

    let candidates = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let candidates = request_candidate_repository
                .list_by_request_id("req-split-done-close-success")
                .await
                .expect("request candidates should read");
            if candidates
                .first()
                .is_some_and(|candidate| candidate.status == RequestCandidateStatus::Success)
            {
                break candidates;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("candidate should be marked success");
    assert_eq!(candidates[0].status_code, Some(200));

    let stored_usage = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let usage = usage_repository
                .find_by_request_id("req-split-done-close-success")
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
    .expect("usage should be marked completed");
    assert_eq!(stored_usage.status_code, Some(200));
    assert_eq!(stored_usage.input_tokens, 7);
    assert_eq!(stored_usage.output_tokens, 11);
    assert_eq!(stored_usage.total_tokens, 18);
}

#[tokio::test]
async fn image_stream_downstream_close_after_done_is_recorded_success() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = AppState::new()
        .expect("app state should build")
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
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-image-done-close-success".into(),
        candidate_id: Some("cand-image-done-close-success".into()),
        provider_name: Some("openai".into()),
        provider_id: "prov-1".into(),
        endpoint_id: "ep-1".into(),
        key_id: "key-1".into(),
        method: "POST".into(),
        url: "https://example.com/v1/images/generations".into(),
        headers: BTreeMap::from([("accept".into(), "text/event-stream".into())]),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "gpt-image-2",
            "prompt": "draw a small image",
            "stream": true
        })),
        stream: true,
        client_api_format: "openai:chat".into(),
        provider_api_format: "openai:image".into(),
        model_name: Some("gpt-image-2".into()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    };
    let frame_stream = stream! {
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(
                b"{\"type\":\"headers\",\"payload\":{\"kind\":\"headers\",\"status_code\":200,\"headers\":{\"content-type\":\"text/event-stream\"}}}\n",
            ));
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(
                b"{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"event: response.output_item.done\\ndata: {\\\"type\\\":\\\"response.output_item.done\\\",\\\"output_index\\\":0,\\\"item\\\":{\\\"id\\\":\\\"ig_1\\\",\\\"type\\\":\\\"image_generation_call\\\",\\\"result\\\":\\\"aGVsbG8=\\\"}}\\n\\nevent: response.completed\\ndata: {\\\"type\\\":\\\"response.completed\\\",\\\"response\\\":{\\\"id\\\":\\\"resp_1\\\",\\\"model\\\":\\\"gpt-image-2\\\",\\\"status\\\":\\\"completed\\\",\\\"usage\\\":null}}\\n\\n\"}}\n",
            ));
            std::future::pending::<()>().await;
        }
        .boxed();

    let response = execute_stream_from_frame_stream(
        &state,
        plan,
        "trace-image-done-close-success",
        &test_decision(),
        "openai_chat_stream",
        Some("openai_chat_stream_success".to_string()),
        Some(json!({
            "request_id": "req-image-done-close-success",
            "candidate_id": "cand-image-done-close-success",
            "candidate_index": 0,
            "retry_index": 0,
            "provider_api_format": "openai:image",
            "client_api_format": "openai:chat",
            "image_request": {
                "size": "1024x1024",
                "quality": "medium"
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
    .expect("execution should return a client response");

    let mut body_stream = response.into_body().into_data_stream();
    let mut body = Vec::new();
    tokio::time::timeout(Duration::from_secs(1), async {
        while !String::from_utf8_lossy(&body).contains("data: [DONE]") {
            let chunk = body_stream
                .next()
                .await
                .expect("body should yield until done")
                .expect("chunk should be ok");
            body.extend_from_slice(&chunk);
        }
    })
    .await
    .expect("final DONE should arrive");
    drop(body_stream);

    let candidates = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let candidates = request_candidate_repository
                .list_by_request_id("req-image-done-close-success")
                .await
                .expect("request candidates should read");
            if candidates
                .first()
                .is_some_and(|candidate| candidate.status == RequestCandidateStatus::Success)
            {
                break candidates;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("candidate should be marked success");
    assert_eq!(candidates[0].status_code, Some(200));

    let stored_usage = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let usage = usage_repository
                .find_by_request_id("req-image-done-close-success")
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
    .expect("usage should be marked completed");
    assert_eq!(stored_usage.status_code, Some(200));
    assert!(stored_usage.total_tokens > 0);
}
