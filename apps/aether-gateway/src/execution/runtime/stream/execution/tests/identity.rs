use super::*;

#[tokio::test]
async fn agent_identity_stream_error_prefetch_is_bounded_and_replayed() {
    let upstream_body = format!(
        "{}{}",
        "x".repeat(crate::execution::runtime::MAX_ERROR_BODY_BYTES),
        "body-after-inspection-limit"
    );
    let expected_body = upstream_body.clone().into_bytes();
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("address should resolve");
    let server = tokio::spawn(async move {
        let app = Router::new().route(
            "/responses",
            any(move || {
                let body = upstream_body.clone();
                async move { (StatusCode::UNAUTHORIZED, body) }
            }),
        );
        axum::serve(listener, app)
            .await
            .expect("server should start");
    });
    let plan = direct_stream_test_plan("bounded-agent-error", format!("http://{addr}/responses"));
    let mut execution = crate::execution::runtime::DirectSyncExecutionRuntime::new()
        .execute_stream(&plan)
        .await
        .expect("stream headers should execute");

    let inspected = prefetch_direct_stream_error_body(&mut execution)
        .await
        .expect("error body should be inspected");

    assert_eq!(
        inspected.len(),
        crate::execution::runtime::MAX_ERROR_BODY_BYTES
    );
    let replayed = collect_direct_execution_body(execution)
        .await
        .expect("prefetched response should replay");
    assert_eq!(replayed, expected_body);
    server.abort();
}

#[tokio::test]
async fn non_agent_stream_401_is_not_prefetched_and_body_passes_through() {
    let upstream_body = br#"{"error":{"code":"ordinary_unauthorized","message":"sign in"}}"#;
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("address should resolve");
    let server = tokio::spawn(async move {
        let app = Router::new().route(
            "/responses",
            any(|| async {
                (
                    StatusCode::UNAUTHORIZED,
                    [(header::CONTENT_TYPE, "application/json")],
                    upstream_body.as_slice(),
                )
            }),
        );
        axum::serve(listener, app)
            .await
            .expect("server should start");
    });
    let mut plan = direct_stream_test_plan("non-agent-401", format!("http://{addr}/responses"));
    plan.provider_name = Some("openai".to_string());
    let repository = provider_catalog_for_stream_auth_plan(&plan, "openai", "api_key", None);
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_provider_transport_reader_for_tests(
                Arc::new(repository),
                DEVELOPMENT_ENCRYPTION_KEY,
            ),
        );

    let execution =
        execute_in_process_stream_with_oauth_retry(&state, &mut plan, "trace-non-agent-401", None)
            .await
            .expect("stream request should execute");

    assert!(execution.prefetched_body.is_empty());
    let replayed = collect_direct_execution_body(execution)
        .await
        .expect("response body should pass through");
    assert_eq!(replayed, upstream_body);
    server.abort();
}

#[tokio::test]
async fn agent_identity_stream_non_task_401_replays_original_body_without_refresh() {
    let upstream_body = br#"{"error":{"code":"account_disabled","message":"account unavailable"}}"#;
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("address should resolve");
    let task_registration_hits = Arc::new(AtomicUsize::new(0));
    let task_registration_hits_for_server = Arc::clone(&task_registration_hits);
    let server = tokio::spawn(async move {
        let app = Router::new()
            .route(
                "/responses",
                any(|| async {
                    (
                        StatusCode::UNAUTHORIZED,
                        [(header::CONTENT_TYPE, "application/json")],
                        upstream_body.as_slice(),
                    )
                }),
            )
            .route(
                "/api/accounts/v1/agent/runtime-test/task/register",
                any(move || {
                    let hits = Arc::clone(&task_registration_hits_for_server);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        Json(json!({"task_id": "unexpected-task"}))
                    }
                }),
            );
        axum::serve(listener, app)
            .await
            .expect("server should start");
    });
    let mut plan =
        direct_stream_test_plan("agent-non-task-401", format!("http://{addr}/responses"));
    let repository = Arc::new(provider_catalog_for_stream_auth_plan(
        &plan,
        "codex",
        "oauth",
        Some(agent_identity_test_auth_config("task-old")),
    ));
    let oauth_refresh =
        aether_provider_transport::LocalOAuthRefreshCoordinator::with_adapters_for_tests(vec![
            Arc::new(
                aether_provider_transport::CodexAgentIdentityRefreshAdapter::default()
                    .with_auth_api_base_url_for_tests(format!("http://{addr}/api/accounts")),
            ),
        ]);
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_provider_catalog_repository_for_tests(repository)
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        )
        .with_oauth_refresh_coordinator_for_tests(oauth_refresh);

    let execution = execute_in_process_stream_with_oauth_retry(
        &state,
        &mut plan,
        "trace-agent-non-task-401",
        None,
    )
    .await
    .expect("stream request should execute");

    assert!(!execution.prefetched_body.is_empty());
    assert_eq!(task_registration_hits.load(Ordering::SeqCst), 0);
    let replayed = collect_direct_execution_body(execution)
        .await
        .expect("response body should replay");
    assert_eq!(replayed, upstream_body);
    server.abort();
}

#[tokio::test]
async fn agent_identity_stream_invalid_task_refreshes_and_retries_once() {
    let upstream_hits = Arc::new(AtomicUsize::new(0));
    let upstream_hits_for_server = Arc::clone(&upstream_hits);
    let task_registration_hits = Arc::new(AtomicUsize::new(0));
    let task_registration_hits_for_server = Arc::clone(&task_registration_hits);
    let observed_authorization = Arc::new(Mutex::new(Vec::<String>::new()));
    let observed_authorization_for_server = Arc::clone(&observed_authorization);
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("address should resolve");
    let server = tokio::spawn(async move {
        let app = Router::new()
            .route(
                "/responses",
                any(move |request: Request| {
                    let hits = Arc::clone(&upstream_hits_for_server);
                    let authorizations = Arc::clone(&observed_authorization_for_server);
                    async move {
                        let authorization = request
                            .headers()
                            .get(header::AUTHORIZATION)
                            .and_then(|value| value.to_str().ok())
                            .unwrap_or_default()
                            .to_string();
                        authorizations
                            .lock()
                            .expect("authorization mutex should lock")
                            .push(authorization);
                        if hits.fetch_add(1, Ordering::SeqCst) == 0 {
                            (
                                StatusCode::UNAUTHORIZED,
                                Json(json!({
                                    "error": {
                                        "code": "invalid_task_id",
                                        "message": "registered task expired"
                                    }
                                })),
                            )
                                .into_response()
                        } else {
                            (StatusCode::OK, Json(json!({"ok": true}))).into_response()
                        }
                    }
                }),
            )
            .route(
                "/api/accounts/v1/agent/runtime-test/task/register",
                any(move || {
                    let hits = Arc::clone(&task_registration_hits_for_server);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        Json(json!({"task_id": "task-new"}))
                    }
                }),
            );
        axum::serve(listener, app)
            .await
            .expect("server should start");
    });
    let mut plan =
        direct_stream_test_plan("agent-invalid-task", format!("http://{addr}/responses"));
    let repository = Arc::new(provider_catalog_for_stream_auth_plan(
        &plan,
        "codex",
        "oauth",
        Some(agent_identity_test_auth_config("task-old")),
    ));
    let oauth_refresh =
        aether_provider_transport::LocalOAuthRefreshCoordinator::with_adapters_for_tests(vec![
            Arc::new(
                aether_provider_transport::CodexAgentIdentityRefreshAdapter::default()
                    .with_auth_api_base_url_for_tests(format!("http://{addr}/api/accounts")),
            ),
        ]);
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_provider_catalog_repository_for_tests(repository)
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        )
        .with_oauth_refresh_coordinator_for_tests(oauth_refresh);
    let transport = state
        .read_provider_transport_snapshot(&plan.provider_id, &plan.endpoint_id, &plan.key_id)
        .await
        .expect("transport should load")
        .expect("transport should exist");
    let initial_authorization = match state
        .resolve_local_oauth_request_auth(&transport)
        .await
        .expect("initial Agent Identity auth should resolve")
        .expect("initial Agent Identity auth should exist")
    {
        aether_provider_transport::LocalResolvedOAuthRequestAuth::Header { name, value } => {
            assert_eq!(name, "authorization");
            value
        }
        aether_provider_transport::LocalResolvedOAuthRequestAuth::Kiro(_) => {
            panic!("Agent Identity should resolve to header auth")
        }
    };
    assert!(
        aether_provider_transport::codex_agent_identity_authorization_matches_transport(
            &transport,
            &initial_authorization,
        )
    );
    plan.headers
        .insert("authorization".to_string(), initial_authorization.clone());

    let execution = execute_in_process_stream_with_oauth_retry(
        &state,
        &mut plan,
        "trace-agent-invalid-task",
        None,
    )
    .await
    .expect("stream request should recover");

    assert_eq!(execution.status_code, 200);
    assert!(execution.prefetched_body.is_empty());
    assert_eq!(upstream_hits.load(Ordering::SeqCst), 2);
    assert_eq!(task_registration_hits.load(Ordering::SeqCst), 1);
    {
        let authorizations = observed_authorization
            .lock()
            .expect("authorization mutex should lock");
        assert_eq!(authorizations.len(), 2);
        assert_eq!(authorizations[0], initial_authorization);
        assert!(authorizations[1].starts_with("AgentAssertion "));
        assert_ne!(authorizations[1], authorizations[0]);
    }
    let replayed = collect_direct_execution_body(execution)
        .await
        .expect("retried response body should read");
    assert_eq!(
        serde_json::from_slice::<Value>(&replayed).expect("response should be JSON"),
        json!({"ok": true})
    );
    server.abort();
}

#[tokio::test]
async fn native_anthropic_embedded_auth_error_refreshes_oauth_and_retries_once() {
    let upstream_hits = Arc::new(AtomicUsize::new(0));
    let upstream_hits_for_server = Arc::clone(&upstream_hits);
    let refresh_hits = Arc::new(AtomicUsize::new(0));
    let refresh_hits_for_server = Arc::clone(&refresh_hits);
    let observed_authorization = Arc::new(Mutex::new(Vec::<String>::new()));
    let observed_authorization_for_server = Arc::clone(&observed_authorization);
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("address should resolve");
    let server = tokio::spawn(async move {
        let app = Router::new()
                .route(
                    "/v1/messages",
                    any(move |request: Request| {
                        let hits = Arc::clone(&upstream_hits_for_server);
                        let authorizations = Arc::clone(&observed_authorization_for_server);
                        async move {
                            authorizations
                                .lock()
                                .expect("authorization mutex should lock")
                                .push(
                                    request
                                        .headers()
                                        .get(header::AUTHORIZATION)
                                        .and_then(|value| value.to_str().ok())
                                        .unwrap_or_default()
                                        .to_string(),
                                );
                            let body = if hits.fetch_add(1, Ordering::SeqCst) == 0 {
                                concat!(
                                    "event: error\n",
                                    "data: {\"type\":\"error\",\"error\":{\"type\":\"authentication_error\",\"message\":\"expired token\"}}\n\n",
                                )
                            } else {
                                concat!(
                                    "event: message_start\n",
                                    "data: {\"type\":\"message_start\",\"message\":{}}\n\n",
                                    "event: message_stop\n",
                                    "data: {\"type\":\"message_stop\"}\n\n",
                                )
                            };
                            (
                                StatusCode::OK,
                                [(header::CONTENT_TYPE, "text/event-stream")],
                                body,
                            )
                                .into_response()
                        }
                    }),
                )
                .route(
                    "/oauth/token",
                    any(move || {
                        let hits = Arc::clone(&refresh_hits_for_server);
                        async move {
                            hits.fetch_add(1, Ordering::SeqCst);
                            Json(json!({
                                "access_token": "fresh-access-token",
                                "refresh_token": "fresh-refresh-token",
                                "expires_in": 3600,
                                "token_type": "Bearer"
                            }))
                        }
                    }),
                );
        axum::serve(listener, app)
            .await
            .expect("server should start");
    });

    let mut plan = native_anthropic_stream_plan("anthropic-embedded-oauth-refresh");
    plan.url = format!("http://{addr}/v1/messages");
    plan.provider_name = Some("claude_code".to_string());
    plan.headers.insert(
        "authorization".to_string(),
        "Bearer stale-access-token".to_string(),
    );
    let repository = Arc::new(provider_catalog_for_stream_auth_plan(
        &plan,
        "claude_code",
        "oauth",
        Some(generic_oauth_test_auth_config("claude_code")),
    ));
    let oauth_refresh =
        aether_provider_transport::LocalOAuthRefreshCoordinator::with_adapters_for_tests(vec![
            Arc::new(
                aether_provider_transport::GenericOAuthRefreshAdapter::default()
                    .with_token_url_for_tests("claude_code", format!("http://{addr}/oauth/token")),
            ),
        ]);
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_provider_catalog_repository_for_tests(repository)
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        )
        .with_oauth_refresh_coordinator_for_tests(oauth_refresh);

    let execution = execute_in_process_stream_with_oauth_retry(
        &state,
        &mut plan,
        "trace-anthropic-embedded-oauth-refresh",
        None,
    )
    .await
    .expect("embedded authentication error should recover");
    let replayed = collect_direct_execution_body(execution)
        .await
        .expect("retried response should read");

    assert_eq!(upstream_hits.load(Ordering::SeqCst), 2);
    assert_eq!(refresh_hits.load(Ordering::SeqCst), 1);
    assert!(String::from_utf8_lossy(&replayed).contains("event: message_start"));
    assert_eq!(
        observed_authorization
            .lock()
            .expect("authorization mutex should lock")
            .as_slice(),
        [
            "Bearer stale-access-token".to_string(),
            "Bearer fresh-access-token".to_string(),
        ]
    );
    server.abort();
}

#[tokio::test]
async fn native_anthropic_http_permission_error_does_not_refresh_oauth() {
    let upstream_hits = Arc::new(AtomicUsize::new(0));
    let upstream_hits_for_server = Arc::clone(&upstream_hits);
    let refresh_hits = Arc::new(AtomicUsize::new(0));
    let refresh_hits_for_server = Arc::clone(&refresh_hits);
    let permission_body = concat!(
        "{\"type\":\"error\",\"error\":{",
        "\"type\":\"permission_error\",",
        "\"message\":\"this token is not authorized for the workspace\"}}",
    );
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("address should resolve");
    let server = tokio::spawn(async move {
        let app = Router::new()
            .route(
                "/v1/messages",
                any(move || {
                    let hits = Arc::clone(&upstream_hits_for_server);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::FORBIDDEN,
                            [(header::CONTENT_TYPE, "application/json")],
                            permission_body,
                        )
                    }
                }),
            )
            .route(
                "/oauth/token",
                any(move || {
                    let hits = Arc::clone(&refresh_hits_for_server);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        Json(json!({
                            "access_token": "unexpected-access-token",
                            "refresh_token": "unexpected-refresh-token",
                            "expires_in": 3600,
                            "token_type": "Bearer"
                        }))
                    }
                }),
            );
        axum::serve(listener, app)
            .await
            .expect("server should start");
    });

    let mut plan = native_anthropic_stream_plan("anthropic-http-oauth-permission");
    plan.url = format!("http://{addr}/v1/messages");
    plan.provider_name = Some("claude_code".to_string());
    plan.headers.insert(
        "authorization".to_string(),
        "Bearer stale-access-token".to_string(),
    );
    let repository = Arc::new(provider_catalog_for_stream_auth_plan(
        &plan,
        "claude_code",
        "oauth",
        Some(generic_oauth_test_auth_config("claude_code")),
    ));
    let oauth_refresh =
        aether_provider_transport::LocalOAuthRefreshCoordinator::with_adapters_for_tests(vec![
            Arc::new(
                aether_provider_transport::GenericOAuthRefreshAdapter::default()
                    .with_token_url_for_tests("claude_code", format!("http://{addr}/oauth/token")),
            ),
        ]);
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_provider_catalog_repository_for_tests(repository)
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        )
        .with_oauth_refresh_coordinator_for_tests(oauth_refresh);

    let execution = execute_in_process_stream_with_oauth_retry(
        &state,
        &mut plan,
        "trace-anthropic-http-oauth-permission",
        None,
    )
    .await
    .expect("permission response should remain available");
    assert_eq!(execution.status_code, StatusCode::FORBIDDEN.as_u16());
    let replayed = collect_direct_execution_body(execution)
        .await
        .expect("permission response should replay");

    assert_eq!(upstream_hits.load(Ordering::SeqCst), 1);
    assert_eq!(refresh_hits.load(Ordering::SeqCst), 0);
    assert_eq!(replayed, permission_body.as_bytes());
    server.abort();
}

#[test]
fn native_anthropic_oauth_prefetch_respects_short_first_byte_timeout() {
    let now = Instant::now();
    let precommit_started_at = now
        .checked_sub(Duration::from_millis(10))
        .expect("precommit start should be representable");
    let upstream_started_at = now
        .checked_sub(Duration::from_millis(90))
        .expect("upstream start should be representable");

    let first_byte_wait = select_direct_anthropic_prefetch_wait(
        precommit_started_at,
        Duration::from_millis(750),
        upstream_started_at,
        Some(Duration::from_millis(100)),
        false,
        now,
    );
    assert_eq!(first_byte_wait.remaining, Duration::from_millis(10));
    assert!(!first_byte_wait.commit_on_timeout);

    let precommit_wait = select_direct_anthropic_prefetch_wait(
        now.checked_sub(Duration::from_millis(750))
            .expect("precommit start should be representable"),
        Duration::from_millis(750),
        upstream_started_at,
        Some(Duration::from_secs(5)),
        false,
        now,
    );
    assert!(precommit_wait.remaining.is_zero());
    assert!(precommit_wait.commit_on_timeout);
}

#[tokio::test]
async fn native_anthropic_oauth_pending_events_do_not_start_a_second_precommit_wait() {
    let request_id = "anthropic-oauth-single-precommit";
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
        yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
            frame_type: StreamFrameType::Data,
            payload: StreamFramePayload::Data {
                chunk_b64: None,
                text: Some(": ping\n\n".to_string()),
            },
        }));
        yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
            frame_type: StreamFrameType::Data,
            payload: StreamFramePayload::Data {
                chunk_b64: None,
                text: Some(
                    "event: future_event\ndata: {\"type\":\"future_event\",\"value\":1}\n\n"
                        .to_string(),
                ),
            },
        }));
        tokio::time::sleep(Duration::from_secs(2)).await;
        yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame::eof()));
    }
    .boxed();
    let response = tokio::time::timeout(
        Duration::from_millis(300),
        execute_stream_from_frame_stream_with_retry_scope(
            &state,
            plan,
            "trace-anthropic-oauth-single-precommit",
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
            true,
            None,
            None,
            None,
            None,
        ),
    )
    .await
    .expect("the committed OAuth prefetch must not be followed by another 750 ms wait")
    .expect("frame stream execution should resolve");

    assert!(response.is_some());
}

#[tokio::test]
async fn native_anthropic_embedded_auth_error_does_not_refresh_api_key() {
    let upstream_hits = Arc::new(AtomicUsize::new(0));
    let upstream_hits_for_server = Arc::clone(&upstream_hits);
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("listener should bind");
    let addr = listener.local_addr().expect("address should resolve");
    let upstream_body = concat!(
            "event: error\n",
            "data: {\"type\":\"error\",\"error\":{\"type\":\"authentication_error\",\"message\":\"invalid key\"}}\n\n",
        );
    let server = tokio::spawn(async move {
        let app = Router::new().route(
            "/v1/messages",
            any(move || {
                let hits = Arc::clone(&upstream_hits_for_server);
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "text/event-stream")],
                        upstream_body,
                    )
                }
            }),
        );
        axum::serve(listener, app)
            .await
            .expect("server should start");
    });

    let mut plan = native_anthropic_stream_plan("anthropic-embedded-api-key");
    plan.url = format!("http://{addr}/v1/messages");
    plan.provider_name = Some("claude_code".to_string());
    plan.headers
        .insert("x-api-key".to_string(), "invalid-api-key".to_string());
    let repository = Arc::new(provider_catalog_for_stream_auth_plan(
        &plan,
        "claude_code",
        "api_key",
        None,
    ));
    let state = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_provider_catalog_repository_for_tests(repository)
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );

    let execution = execute_in_process_stream_with_oauth_retry(
        &state,
        &mut plan,
        "trace-anthropic-embedded-api-key",
        None,
    )
    .await
    .expect("API-key error response should remain available");
    let replayed = collect_direct_execution_body(execution)
        .await
        .expect("prefetched API-key error should replay");

    assert_eq!(upstream_hits.load(Ordering::SeqCst), 1);
    assert_eq!(replayed, upstream_body.as_bytes());
    server.abort();
}
