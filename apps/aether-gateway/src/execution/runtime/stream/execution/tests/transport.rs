use super::*;

#[tokio::test]
async fn stream_attempt_records_first_data_as_streaming_before_terminal_telemetry() {
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("local addr should resolve");
    let first_data_seen = Arc::new(Notify::new());
    let release_terminal = Arc::new(Notify::new());
    let first_data_seen_for_route = Arc::clone(&first_data_seen);
    let release_terminal_for_route = Arc::clone(&release_terminal);
    let server = tokio::spawn(async move {
        let app = Router::new().route(
                "/v1/execute/stream",
                any(move |_request: Request| {
                    let first_data_seen = Arc::clone(&first_data_seen_for_route);
                    let release_terminal = Arc::clone(&release_terminal_for_route);
                    async move {
                        let frames = stream! {
                            yield Ok::<Bytes, Infallible>(Bytes::from_static(
                                b"{\"type\":\"headers\",\"payload\":{\"kind\":\"headers\",\"status_code\":200,\"headers\":{\"content-type\":\"text/event-stream\"}}}\n",
                            ));
                            tokio::time::sleep(Duration::from_millis(10)).await;
                            yield Ok::<Bytes, Infallible>(Bytes::from_static(
                                b"{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"event: response.output_text.delta\\ndata: {\\\"type\\\":\\\"response.output_text.delta\\\",\\\"delta\\\":\\\"hi\\\"}\\n\\n\"}}\n",
                            ));
                            first_data_seen.notify_one();
                            release_terminal.notified().await;
                            yield Ok::<Bytes, Infallible>(Bytes::from_static(
                                b"{\"type\":\"telemetry\",\"payload\":{\"kind\":\"telemetry\",\"telemetry\":{\"ttfb_ms\":123,\"elapsed_ms\":456}}}\n",
                            ));
                            yield Ok::<Bytes, Infallible>(Bytes::from_static(
                                b"{\"type\":\"eof\",\"payload\":{\"kind\":\"eof\"}}\n",
                            ));
                        };
                        let mut response = axum::http::Response::new(Body::from_stream(frames));
                        response.headers_mut().insert(
                            header::CONTENT_TYPE,
                            HeaderValue::from_static("application/x-ndjson"),
                        );
                        response
                    }
                }),
            );
        axum::serve(listener, app)
            .await
            .expect("server should start");
    });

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
        })
        .with_execution_runtime_override_base_url(format!("http://{addr}"));
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-live-stream-first-data".into(),
        candidate_id: Some("cand-live-stream-first-data".into()),
        provider_name: Some("openai".into()),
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
            "model": "gpt-5.4",
            "input": "hello",
            "stream": true
        })),
        stream: true,
        client_api_format: "openai:responses".into(),
        provider_api_format: "openai:responses".into(),
        model_name: Some("gpt-5.4".into()),
        proxy: None,
        transport_profile: None,
        timeouts: Some(ExecutionTimeouts {
            connect_ms: Some(5_000),
            total_ms: Some(5_000),
            ..ExecutionTimeouts::default()
        }),
    };
    let decision = GatewayControlDecision::synthetic(
        "/v1/responses",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("cli".to_string()),
        Some("openai:responses".to_string()),
    )
    .with_execution_runtime_candidate(true);

    let response = execute_stream_attempt(
        &state,
        plan,
        "trace-live-stream-first-data",
        &decision,
        "openai_responses_stream",
        None,
        Some(json!({
            "provider_api_format": "openai:responses",
            "client_api_format": "openai:responses",
        })),
    )
    .await
    .expect("execution should succeed")
    .expect("execution should return a client response");

    first_data_seen.notified().await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let live_usage = loop {
        let usage = usage_repository
            .find_by_request_id("req-live-stream-first-data")
            .await
            .expect("usage should read");
        if usage
            .as_ref()
            .is_some_and(|usage| usage.status == "streaming" && usage.first_byte_time_ms.is_some())
        {
            break usage.expect("live usage should exist");
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "usage should record streaming status with first byte before terminal telemetry"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    };

    assert_eq!(live_usage.status, "streaming");
    assert!(live_usage.first_byte_time_ms.is_some());

    release_terminal.notify_one();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    let text = String::from_utf8(body.to_vec()).expect("response body should be utf8");
    assert!(text.contains("response.output_text.delta"));

    server.abort();
}

#[tokio::test]
async fn stream_attempt_records_first_stream_event_before_visible_text() {
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("local addr should resolve");
    let first_event_seen = Arc::new(Notify::new());
    let release_text = Arc::new(Notify::new());
    let text_seen = Arc::new(Notify::new());
    let release_terminal = Arc::new(Notify::new());
    let first_event_seen_for_route = Arc::clone(&first_event_seen);
    let release_text_for_route = Arc::clone(&release_text);
    let text_seen_for_route = Arc::clone(&text_seen);
    let release_terminal_for_route = Arc::clone(&release_terminal);
    let server = tokio::spawn(async move {
        let app = Router::new().route(
                "/v1/execute/stream",
                any(move |_request: Request| {
                    let first_event_seen = Arc::clone(&first_event_seen_for_route);
                    let release_text = Arc::clone(&release_text_for_route);
                    let text_seen = Arc::clone(&text_seen_for_route);
                    let release_terminal = Arc::clone(&release_terminal_for_route);
                    async move {
                        let frames = stream! {
                            yield Ok::<Bytes, Infallible>(Bytes::from_static(
                                b"{\"type\":\"headers\",\"payload\":{\"kind\":\"headers\",\"status_code\":200,\"headers\":{\"content-type\":\"text/event-stream\"}}}\n",
                            ));
                            yield Ok::<Bytes, Infallible>(Bytes::from_static(
                                b"{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"\"}}\n",
                            ));
                            yield Ok::<Bytes, Infallible>(Bytes::from_static(
                                b"{\"type\":\"telemetry\",\"payload\":{\"kind\":\"telemetry\",\"telemetry\":{\"ttfb_ms\":11,\"elapsed_ms\":12}}}\n",
                            ));
                            first_event_seen.notify_one();
                            release_text.notified().await;
                            yield Ok::<Bytes, Infallible>(Bytes::from_static(
                                b"{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"data: {\\\"choices\\\":[{\\\"delta\\\":{\\\"content\\\":\\\"hello\\\"}}]}\\n\\n\"}}\n",
                            ));
                            text_seen.notify_one();
                            release_terminal.notified().await;
                            yield Ok::<Bytes, Infallible>(Bytes::from_static(
                                b"{\"type\":\"telemetry\",\"payload\":{\"kind\":\"telemetry\",\"telemetry\":{\"elapsed_ms\":50}}}\n",
                            ));
                            yield Ok::<Bytes, Infallible>(Bytes::from_static(
                                b"{\"type\":\"eof\",\"payload\":{\"kind\":\"eof\"}}\n",
                            ));
                        };
                        let mut response = axum::http::Response::new(Body::from_stream(frames));
                        response.headers_mut().insert(
                            header::CONTENT_TYPE,
                            HeaderValue::from_static("application/x-ndjson"),
                        );
                        response
                    }
                }),
            );
        axum::serve(listener, app)
            .await
            .expect("server should start");
    });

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
        })
        .with_execution_runtime_override_base_url(format!("http://{addr}"));
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-live-stream-first-event".into(),
        candidate_id: Some("cand-live-stream-first-event".into()),
        provider_name: Some("openai".into()),
        provider_id: "prov-1".into(),
        endpoint_id: "ep-1".into(),
        key_id: "key-1".into(),
        method: "POST".into(),
        url: "https://api.openai.com/v1/chat/completions".into(),
        headers: BTreeMap::from([
            ("content-type".into(), "application/json".into()),
            ("accept".into(), "text/event-stream".into()),
        ]),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "gpt-5.4",
            "messages": [{"role": "user", "content": "hello"}],
            "stream": true
        })),
        stream: true,
        client_api_format: "openai:chat".into(),
        provider_api_format: "openai:chat".into(),
        model_name: Some("gpt-5.4".into()),
        proxy: None,
        transport_profile: None,
        timeouts: Some(ExecutionTimeouts {
            connect_ms: Some(5_000),
            total_ms: Some(5_000),
            ..ExecutionTimeouts::default()
        }),
    };
    let decision = GatewayControlDecision::synthetic(
        "/v1/chat/completions",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("chat".to_string()),
        Some("openai:chat".to_string()),
    )
    .with_execution_runtime_candidate(true);

    let execution_task = tokio::spawn(async move {
        execute_stream_attempt(
            &state,
            plan,
            "trace-live-stream-first-event",
            &decision,
            "openai_chat_stream",
            None,
            Some(json!({
                "provider_api_format": "openai:chat",
                "client_api_format": "openai:chat",
            })),
        )
        .await
    });

    first_event_seen.notified().await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let first_event_usage = loop {
        let usage = usage_repository
            .find_by_request_id("req-live-stream-first-event")
            .await
            .expect("usage should read");
        if usage
            .as_ref()
            .is_some_and(|usage| usage.status == "streaming" && usage.first_byte_time_ms.is_some())
        {
            break usage.expect("streaming usage should exist");
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "usage should record first byte on the first upstream stream event"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert!(first_event_usage.first_byte_time_ms.is_some());
    assert!(!execution_task.is_finished());

    release_text.notify_one();
    text_seen.notified().await;
    let response = tokio::time::timeout(Duration::from_secs(1), execution_task)
        .await
        .expect("semantic text should commit the response")
        .expect("execution task should complete")
        .expect("execution should succeed")
        .expect("execution should return a client response");

    release_terminal.notify_one();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    let text = String::from_utf8(body.to_vec()).expect("response body should be utf8");
    assert!(text.contains("\"content\":\"hello\""));

    server.abort();
}

#[tokio::test]
async fn stream_attempt_bridges_sync_json_body_from_remote_runtime_to_sse() {
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("local addr should resolve");
    let server = tokio::spawn(async move {
        let app = Router::new().route(
                "/v1/execute/stream",
                any(|_request: Request| async move {
                    let frames = concat!(
                        "{\"type\":\"headers\",\"payload\":{\"kind\":\"headers\",\"status_code\":200,\"headers\":{\"content-type\":\"application/json\"}}}\n",
                        "{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"{\\\"id\\\":\\\"resp-remote-runtime-sync-json-123\\\",\\\"object\\\":\\\"response\\\",\\\"model\\\":\\\"gpt-5.4\\\",\\\"status\\\":\\\"completed\\\",\\\"output\\\":[{\\\"type\\\":\\\"message\\\",\\\"id\\\":\\\"msg-remote-runtime-sync-json-123\\\",\\\"role\\\":\\\"assistant\\\",\\\"content\\\":[{\\\"type\\\":\\\"output_text\\\",\\\"text\\\":\\\"Hello from remote runtime sync json\\\",\\\"annotations\\\":[]}]}],\\\"usage\\\":{\\\"input_tokens\\\":1,\\\"output_tokens\\\":2,\\\"total_tokens\\\":3}}\"}}\n",
                        "{\"type\":\"telemetry\",\"payload\":{\"kind\":\"telemetry\",\"telemetry\":{\"elapsed_ms\":41}}}\n",
                        "{\"type\":\"eof\",\"payload\":{\"kind\":\"eof\"}}\n"
                    );
                    let mut response = axum::http::Response::new(Body::from(frames));
                    response.headers_mut().insert(
                        header::CONTENT_TYPE,
                        HeaderValue::from_static("application/x-ndjson"),
                    );
                    response
                }),
            );
        axum::serve(listener, app)
            .await
            .expect("server should start");
    });

    let state = AppState::new()
        .expect("app state should build")
        .with_execution_runtime_override_base_url(format!("http://{addr}"));
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-remote-runtime-sync-json-stream".into(),
        candidate_id: Some("cand-remote-runtime-sync-json-stream".into()),
        provider_name: Some("openai".into()),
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
            "model": "gpt-5.4",
            "input": "hello",
            "stream": true
        })),
        stream: true,
        client_api_format: "openai:responses".into(),
        provider_api_format: "openai:responses".into(),
        model_name: Some("gpt-5.4".into()),
        proxy: None,
        transport_profile: None,
        timeouts: Some(ExecutionTimeouts {
            connect_ms: Some(5_000),
            total_ms: Some(5_000),
            ..ExecutionTimeouts::default()
        }),
    };
    let decision = GatewayControlDecision::synthetic(
        "/v1/responses",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("cli".to_string()),
        Some("openai:responses".to_string()),
    )
    .with_execution_runtime_candidate(true);

    let response = execute_stream_attempt(
        &state,
        plan,
        "trace-remote-runtime-sync-json-stream",
        &decision,
        "openai_responses_stream",
        None,
        Some(json!({
            "provider_api_format": "openai:responses",
            "client_api_format": "openai:responses",
            "upstream_is_stream": true,
        })),
    )
    .await
    .expect("execution should succeed")
    .expect("execution should return a client response");

    assert_eq!(
        response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("text/event-stream")
    );
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    let text = String::from_utf8(body.to_vec()).expect("response body should be utf8");
    assert!(text.contains("event: response.output_text.delta"));
    assert!(text.contains("Hello from remote runtime sync json"));
    assert!(text.contains("event: response.completed"));

    server.abort();
}

#[tokio::test]
async fn stream_attempt_rewrites_redirect_to_structured_failure() {
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("local addr should resolve");
    let server = tokio::spawn(async move {
        let app = Router::new().route(
                "/v1/execute/stream",
                any(|_request: Request| async move {
                    let frames = concat!(
                        "{\"type\":\"headers\",\"payload\":{\"kind\":\"headers\",\"status_code\":302,\"headers\":{\"location\":\"/\",\"content-type\":\"text/html\",\"content-length\":\"0\"}}}\n",
                        "{\"type\":\"eof\",\"payload\":{\"kind\":\"eof\"}}\n"
                    );
                    let mut response = axum::http::Response::new(Body::from(frames));
                    response.headers_mut().insert(
                        header::CONTENT_TYPE,
                        HeaderValue::from_static("application/x-ndjson"),
                    );
                    response
                }),
            );
        axum::serve(listener, app)
            .await
            .expect("server should start");
    });

    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_request_candidate_and_usage_repository_for_tests(
                Arc::clone(&request_candidate_repository),
                Arc::clone(&usage_repository),
            )
            .with_system_config_values_for_tests([(
                "request_record_level".to_string(),
                json!("full"),
            )]),
        )
        .with_usage_runtime_for_tests(UsageRuntimeConfig {
            enabled: true,
            ..UsageRuntimeConfig::default()
        })
        .with_execution_runtime_override_base_url(format!("http://{addr}"));
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-remote-runtime-stream-redirect".into(),
        candidate_id: Some("cand-remote-runtime-stream-redirect".into()),
        provider_name: Some("ChatGPTWeb".into()),
        provider_id: "prov-redirect".into(),
        endpoint_id: "ep-redirect".into(),
        key_id: "key-redirect".into(),
        method: "POST".into(),
        url: "https://chatgpt.com/backend-api/codex/responses".into(),
        headers: BTreeMap::from([
            ("content-type".into(), "application/json".into()),
            ("accept".into(), "text/event-stream".into()),
        ]),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({
            "model": "gpt-5.4",
            "input": "hello",
            "stream": true
        })),
        stream: true,
        client_api_format: "gemini:generate_content".into(),
        provider_api_format: "openai:responses".into(),
        model_name: Some("gemini-3.1-flash-image-preview".into()),
        proxy: None,
        transport_profile: None,
        timeouts: Some(ExecutionTimeouts {
            connect_ms: Some(5_000),
            total_ms: Some(5_000),
            ..ExecutionTimeouts::default()
        }),
    };
    let decision = GatewayControlDecision::synthetic(
        "/v1beta/models/gemini-3.1-flash-image-preview:streamGenerateContent",
        Some("ai_public".to_string()),
        Some("gemini".to_string()),
        Some("generate_content".to_string()),
        Some("gemini:generate_content".to_string()),
    )
    .with_execution_runtime_candidate(true);

    let response = execute_stream_attempt(
        &state,
        plan,
        "trace-remote-runtime-stream-redirect",
        &decision,
        "gemini_chat_stream",
        None,
        Some(json!({
            "request_id": "req-remote-runtime-stream-redirect",
            "candidate_id": "cand-remote-runtime-stream-redirect",
            "candidate_index": 0,
            "retry_index": 0,
            "provider_api_format": "openai:responses",
            "client_api_format": "gemini:generate_content",
            "needs_conversion": true
        })),
    )
    .await
    .expect("execution should succeed")
    .expect("execution should return a client response");

    assert_eq!(response.status(), axum::http::StatusCode::BAD_GATEWAY);
    assert_eq!(
        response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    assert_eq!(
        response
            .headers()
            .get("x-aether-upstream-status")
            .and_then(|value| value.to_str().ok()),
        Some("302")
    );
    assert!(
        response.headers().get(header::LOCATION).is_none(),
        "redirect location should not be forwarded to AI clients"
    );
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    let body_json: Value =
        serde_json::from_slice(&body).expect("response body should decode as json");
    assert_eq!(
        body_json["error"]["type"],
        json!("execution_runtime_non_success_status")
    );
    assert_eq!(body_json["error"]["upstream_status"], json!(302));
    assert_eq!(body_json["error"]["location"], json!("/"));
    assert!(body_json["error"]["message"]
        .as_str()
        .is_some_and(|value| value.contains("non-success status 302")));

    let usage = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Some(usage) = usage_repository
                .find_by_request_id("req-remote-runtime-stream-redirect")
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

    assert_eq!(usage.status_code, Some(302));
    assert_eq!(usage.error_category.as_deref(), Some("redirect"));
    assert!(usage.error_message.is_none());
    assert_eq!(
        usage.client_response_headers.as_ref().unwrap()["content-type"],
        json!("application/json")
    );
    assert_eq!(
        usage.response_headers.as_ref().unwrap()["content-type"],
        json!("text/html")
    );
    assert!(
        usage.response_body.is_none(),
        "upstream redirect did not include a body"
    );
    assert_eq!(usage.client_response_body.as_ref(), Some(&body_json));
    let candidates = request_candidate_repository
        .list_by_request_id("req-remote-runtime-stream-redirect")
        .await
        .expect("candidate trace should read");
    let candidate_extra = candidates
        .first()
        .and_then(|candidate| candidate.extra_data.as_ref())
        .expect("failed candidate extra_data should exist");
    assert_eq!(
        candidate_extra["upstream_response"]["status_code"],
        json!(302)
    );
    assert_eq!(
        candidate_extra["upstream_response"]["headers"]["location"],
        "/"
    );
    assert!(candidate_extra["upstream_response"].get("body").is_none());
    assert!(candidate_extra.get("client_response").is_none());

    server.abort();
}

#[tokio::test]
async fn stream_attempt_bridges_openai_image_sync_json_from_remote_runtime_to_image_sse() {
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("local addr should resolve");
    let server = tokio::spawn(async move {
        let app = Router::new().route(
                "/v1/execute/stream",
                any(|_request: Request| async move {
                    let frames = concat!(
                        "{\"type\":\"headers\",\"payload\":{\"kind\":\"headers\",\"status_code\":200,\"headers\":{\"content-type\":\"application/json\"}}}\n",
                        "{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"{\\\"created\\\":1776972364,\\\"data\\\":[{\\\"b64_json\\\":\\\"aGVsbG8=\\\"}],\\\"usage\\\":{\\\"total_tokens\\\":100,\\\"input_tokens\\\":50,\\\"output_tokens\\\":50,\\\"input_tokens_details\\\":{\\\"text_tokens\\\":10,\\\"image_tokens\\\":40}}}\"}}\n",
                        "{\"type\":\"telemetry\",\"payload\":{\"kind\":\"telemetry\",\"telemetry\":{\"elapsed_ms\":41}}}\n",
                        "{\"type\":\"eof\",\"payload\":{\"kind\":\"eof\"}}\n"
                    );
                    let mut response = axum::http::Response::new(Body::from(frames));
                    response.headers_mut().insert(
                        header::CONTENT_TYPE,
                        HeaderValue::from_static("application/x-ndjson"),
                    );
                    response
                }),
            );
        axum::serve(listener, app)
            .await
            .expect("server should start");
    });

    let state = AppState::new()
        .expect("app state should build")
        .with_execution_runtime_override_base_url(format!("http://{addr}"));
    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-remote-runtime-image-sync-json-stream".into(),
        candidate_id: Some("cand-remote-runtime-image-sync-json-stream".into()),
        provider_name: Some("openai".into()),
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
            connect_ms: Some(5_000),
            total_ms: Some(5_000),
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

    let response = execute_stream_attempt(
        &state,
        plan,
        "trace-remote-runtime-image-sync-json-stream",
        &decision,
        "openai_image_stream",
        None,
        Some(json!({
            "provider_api_format": "openai:image",
            "client_api_format": "openai:image",
            "mapped_model": "gpt-image-1",
            "image_request": {
                "operation": "generate"
            }
        })),
    )
    .await
    .expect("execution should succeed")
    .expect("execution should return a client response");

    assert_eq!(
        response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("text/event-stream")
    );
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    let text = String::from_utf8(body.to_vec()).expect("response body should be utf8");
    assert!(text.contains("event: image_generation.completed"));
    assert!(text.contains("\"type\":\"image_generation.completed\""));
    assert!(text.contains("\"b64_json\":\"aGVsbG8=\""));
    assert!(text.contains("\"total_tokens\":100"));

    server.abort();
}

#[tokio::test]
async fn stream_attempt_sanitizes_local_tunnel_error_before_first_data() {
    let state = authenticated_local_tunnel_test_state();
    let tunnel_app = state.tunnel.app_state();
    let (proxy_tx, mut proxy_rx) = aether_runtime_base::bounded_queue(8);
    let (proxy_close_tx, _) = watch::channel(false);
    tunnel_app.hub.register_proxy(Arc::new(
        TunnelProxyConn::new(
            901,
            "node-1".to_string(),
            "Node 1".to_string(),
            proxy_tx,
            proxy_close_tx,
            16,
            2,
        )
        .with_tunnel_generation(LOCAL_TUNNEL_TEST_GENERATION.to_string())
        .with_authenticated_key(LOCAL_TUNNEL_TEST_PSK.to_string()),
    ));

    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-client-stream-error-1".into(),
        candidate_id: Some("cand-client-stream-error-1".into()),
        provider_name: Some("openai".into()),
        provider_id: "prov-1".into(),
        endpoint_id: "ep-1".into(),
        key_id: "key-1".into(),
        method: "POST".into(),
        url: "https://example.com/chat".into(),
        headers: BTreeMap::from([("content-type".into(), "application/json".into())]),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"stream": true})),
        stream: true,
        client_api_format: "openai:chat".into(),
        provider_api_format: "openai:chat".into(),
        model_name: Some("gpt-5".into()),
        proxy: Some(tunnel_proxy_snapshot("http://127.0.0.1:1".to_string())),
        transport_profile: None,
        timeouts: Some(ExecutionTimeouts {
            connect_ms: Some(5_000),
            total_ms: Some(5_000),
            ..ExecutionTimeouts::default()
        }),
    };
    let decision = test_decision();

    let state_for_task = state.clone();
    let plan_for_task = plan.clone();
    let decision_for_task = decision.clone();
    let execution_task = tokio::spawn(async move {
        execute_stream_attempt(
            &state_for_task,
            plan_for_task,
            "trace-local-stream-client-error",
            &decision_for_task,
            "openai_chat_stream",
            None,
            Some(json!({
                "client_api_format": "openai:chat",
                "provider_api_format": "openai:chat",
            })),
        )
        .await
    });

    let request_headers = match recv_tunnel_test_frame(&mut proxy_rx, "headers frame").await {
        Message::Binary(data) => data,
        other => panic!("unexpected message: {other:?}"),
    };
    let request_header = tunnel_protocol::FrameHeader::parse(&request_headers)
        .expect("request header frame should parse");
    assert_eq!(request_header.msg_type, tunnel_protocol::REQUEST_HEADERS);

    let request_body = match recv_tunnel_test_frame(&mut proxy_rx, "body frame").await {
        Message::Binary(data) => data,
        other => panic!("unexpected message: {other:?}"),
    };
    let request_body_header = tunnel_protocol::FrameHeader::parse(&request_body)
        .expect("request body frame should parse");
    assert_eq!(request_body_header.msg_type, tunnel_protocol::REQUEST_BODY);

    let response_meta = tunnel_protocol::ResponseMeta {
        status: 200,
        // Use a non-SSE content type so direct finalize prefetch stays enabled and the
        // pre-body tunnel error is surfaced as a client-visible structured error response.
        headers: vec![("content-type".to_string(), "application/json".to_string())],
    };
    let response_payload =
        serde_json::to_vec(&response_meta).expect("response meta should serialize");
    let mut response_headers_frame = tunnel_protocol::encode_frame(
        request_header.stream_id,
        tunnel_protocol::RESPONSE_HEADERS,
        0,
        &response_payload,
    );
    tunnel_app
        .hub
        .handle_proxy_frame(901, &mut response_headers_frame)
        .await;

    let original_error = "proxy disconnected before first upstream event";
    let mut response_error_frame =
        tunnel_protocol::encode_stream_error(request_header.stream_id, original_error);
    tunnel_app
        .hub
        .handle_proxy_frame(901, &mut response_error_frame)
        .await;

    let response = execution_task
        .await
        .expect("execution task should complete")
        .expect("execution should succeed")
        .expect("execution should return a client response");

    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    let body_json: Value =
        serde_json::from_slice(&body).expect("response body should decode as json");

    let error_message = body_json
        .get("error")
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
        .expect("response body should contain error.message");

    assert_eq!(error_message, "Upstream response stream failed");
    assert!(!error_message.contains(original_error));
}

#[tokio::test]
async fn stream_attempt_emits_terminal_sse_error_event_after_body_started() {
    let state = authenticated_local_tunnel_test_state();
    let tunnel_app = state.tunnel.app_state();
    let (proxy_tx, mut proxy_rx) = aether_runtime_base::bounded_queue(8);
    let (proxy_close_tx, _) = watch::channel(false);
    tunnel_app.hub.register_proxy(Arc::new(
        TunnelProxyConn::new(
            902,
            "node-1".to_string(),
            "Node 1".to_string(),
            proxy_tx,
            proxy_close_tx,
            16,
            2,
        )
        .with_tunnel_generation(LOCAL_TUNNEL_TEST_GENERATION.to_string())
        .with_authenticated_key(LOCAL_TUNNEL_TEST_PSK.to_string()),
    ));

    let plan = ExecutionPlan {
        target: Default::default(),
        request_id: "req-client-stream-sse-error-1".into(),
        candidate_id: Some("cand-client-stream-sse-error-1".into()),
        provider_name: Some("openai".into()),
        provider_id: "prov-1".into(),
        endpoint_id: "ep-1".into(),
        key_id: "key-1".into(),
        method: "POST".into(),
        url: "https://example.com/chat".into(),
        headers: BTreeMap::from([("content-type".into(), "application/json".into())]),
        content_type: Some("application/json".into()),
        content_encoding: None,
        body: RequestBody::from_json(json!({"stream": true})),
        stream: true,
        client_api_format: "openai:chat".into(),
        provider_api_format: "openai:chat".into(),
        model_name: Some("gpt-5".into()),
        proxy: Some(tunnel_proxy_snapshot("http://127.0.0.1:1".to_string())),
        transport_profile: None,
        timeouts: Some(ExecutionTimeouts {
            connect_ms: Some(5_000),
            total_ms: Some(5_000),
            ..ExecutionTimeouts::default()
        }),
    };
    let decision = test_decision();

    let state_for_task = state.clone();
    let plan_for_task = plan.clone();
    let decision_for_task = decision.clone();
    let execution_task = tokio::spawn(async move {
        execute_stream_attempt(
            &state_for_task,
            plan_for_task,
            "trace-local-stream-sse-error",
            &decision_for_task,
            "openai_chat_stream",
            None,
            Some(json!({
                "client_api_format": "openai:chat",
                "provider_api_format": "openai:chat",
            })),
        )
        .await
    });

    let request_headers = match recv_tunnel_test_frame(&mut proxy_rx, "headers frame").await {
        Message::Binary(data) => data,
        other => panic!("unexpected message: {other:?}"),
    };
    let request_header = tunnel_protocol::FrameHeader::parse(&request_headers)
        .expect("request header frame should parse");
    assert_eq!(request_header.msg_type, tunnel_protocol::REQUEST_HEADERS);

    let request_body = match recv_tunnel_test_frame(&mut proxy_rx, "body frame").await {
        Message::Binary(data) => data,
        other => panic!("unexpected message: {other:?}"),
    };
    let request_body_header = tunnel_protocol::FrameHeader::parse(&request_body)
        .expect("request body frame should parse");
    assert_eq!(request_body_header.msg_type, tunnel_protocol::REQUEST_BODY);

    let response_meta = tunnel_protocol::ResponseMeta {
        status: 200,
        headers: vec![("content-type".to_string(), "text/event-stream".to_string())],
    };
    let response_payload =
        serde_json::to_vec(&response_meta).expect("response meta should serialize");
    let mut response_headers_frame = tunnel_protocol::encode_frame(
        request_header.stream_id,
        tunnel_protocol::RESPONSE_HEADERS,
        0,
        &response_payload,
    );
    tunnel_app
        .hub
        .handle_proxy_frame(902, &mut response_headers_frame)
        .await;

    let mut response_body_frame = tunnel_protocol::encode_frame(
        request_header.stream_id,
        tunnel_protocol::RESPONSE_BODY,
        0,
        b"data: hello\n\n",
    );
    tunnel_app
        .hub
        .handle_proxy_frame(902, &mut response_body_frame)
        .await;

    let response = execution_task
        .await
        .expect("execution task should complete")
        .expect("execution should succeed")
        .expect("execution should return a client response");
    assert_eq!(
        response
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("text/event-stream")
    );

    let body_task = tokio::spawn(async move {
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body should read");
        String::from_utf8(body.to_vec()).expect("response body should be utf8")
    });

    let original_error = "proxy disconnected while forwarding upstream body";
    let mut response_error_frame =
        tunnel_protocol::encode_stream_error(request_header.stream_id, original_error);
    tunnel_app
        .hub
        .handle_proxy_frame(902, &mut response_error_frame)
        .await;

    let body = body_task.await.expect("body task should complete");
    assert!(body.contains("data: hello\n\n"));
    assert!(body.contains("data: {\"error\":"));
    assert!(body.contains("Upstream response stream failed"));
    assert!(!body.contains(original_error));
    assert!(body.contains("data: [DONE]\n\n"));
}
