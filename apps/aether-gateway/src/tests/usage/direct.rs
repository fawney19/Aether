use super::{
    any, build_router_with_state, build_state_with_execution_runtime_override, hash_api_key, json,
    sample_local_openai_auth_snapshot, sample_local_openai_candidate_row,
    sample_local_openai_endpoint, sample_local_openai_key, sample_local_openai_provider,
    start_server, Arc, Body, GatewayDataState, HeaderValue, InMemoryAuthApiKeySnapshotRepository,
    InMemoryMinimalCandidateSelectionReadRepository, InMemoryProviderCatalogReadRepository,
    InMemoryRequestCandidateRepository, InMemoryUsageReadRepository, Json, Request, Response,
    Router, StatusCode, UsageReadRepository, UsageRuntimeConfig, DEVELOPMENT_ENCRYPTION_KEY,
    TRACE_ID_HEADER,
};

fn large_request_body(stream: bool) -> String {
    let large_message = "x".repeat(128 * 1024);
    serde_json::to_string(&json!({
        "model": "gpt-5",
        "messages": [{"role": "user", "content": large_message}],
        "stream": stream
    }))
    .expect("request body should encode")
}

fn run_async_test_on_large_stack<F>(name: &'static str, future: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let handle = std::thread::Builder::new()
        .name(name.to_string())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("tokio runtime should build")
                .block_on(future);
        })
        .expect("large-stack usage direct test thread should spawn");

    if let Err(payload) = handle.join() {
        std::panic::resume_unwind(payload);
    }
}

#[test]
fn gateway_records_usage_for_execution_runtime_sync_when_runtime_enabled() {
    run_async_test_on_large_stack(
        "gateway_records_usage_for_execution_runtime_sync_when_runtime_enabled",
        gateway_records_usage_for_execution_runtime_sync_when_runtime_enabled_impl(),
    );
}

async fn gateway_records_usage_for_execution_runtime_sync_when_runtime_enabled_impl() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());

    let upstream = Router::new().route(
        "/api/internal/gateway/report-sync",
        any(|_request: Request| async move { Json(json!({"ok": true})) }),
    );

    let execution_runtime = Router::new().route(
        "/v1/execute/sync",
        any(|_request: Request| async move {
            Json(json!({
                "request_id": "req-usage-sync-123",
                "status_code": 200,
                "headers": {
                    "content-type": "application/json"
                },
                "body": {
                    "json_body": {
                        "id": "chatcmpl-usage-sync-123",
                        "usage": {
                            "input_tokens": 3,
                            "output_tokens": 5,
                            "total_tokens": 8
                        }
                    }
                },
                "telemetry": {
                    "elapsed_ms": 45
                }
            }))
        }),
    );

    let auth_repository = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed(vec![(
        Some(hash_api_key("sk-client-openai-usage-sync")),
        sample_local_openai_auth_snapshot("api-key-usage-sync-123", "user-usage-sync-123"),
    )]));
    let candidate_selection_repository =
        Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(vec![
            sample_local_openai_candidate_row(),
        ]));
    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_local_openai_provider()],
        vec![sample_local_openai_endpoint()],
        vec![sample_local_openai_key()],
    ));

    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let (execution_runtime_url, execution_runtime_handle) = start_server(execution_runtime).await;
    let gateway_state =
        build_state_with_execution_runtime_override(execution_runtime_url)
            .with_data_state_for_tests(
                GatewayDataState::with_auth_candidate_selection_provider_catalog_request_candidates_and_usage_for_tests(
                    auth_repository,
                    candidate_selection_repository,
                    provider_catalog_repository,
                    Arc::clone(&request_candidate_repository),
                    Arc::clone(&usage_repository),
                    DEVELOPMENT_ENCRYPTION_KEY,
                ),
            )
            .with_usage_runtime_for_tests(UsageRuntimeConfig {
                enabled: true,
                ..UsageRuntimeConfig::default()
            });
    let gateway = build_router_with_state(gateway_state);
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let response = reqwest::Client::new()
        .post(format!("{gateway_url}/v1/chat/completions"))
        .header(http::header::CONTENT_TYPE, "application/json")
        .header(
            http::header::AUTHORIZATION,
            "Bearer sk-client-openai-usage-sync",
        )
        .header(TRACE_ID_HEADER, "req-usage-sync-123")
        .body("{\"model\":\"gpt-5\",\"messages\":[]}")
        .send()
        .await
        .expect("request should succeed");

    assert_eq!(response.status(), StatusCode::OK);

    let mut stored = None;
    for _ in 0..50 {
        stored = usage_repository
            .find_by_request_id("req-usage-sync-123")
            .await
            .expect("usage lookup should succeed");
        if stored
            .as_ref()
            .is_some_and(|usage| usage.status == "completed")
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let stored = stored.expect("usage should be recorded");
    assert_eq!(stored.status, "completed");
    assert_eq!(stored.billing_status, "pending");
    assert_eq!(stored.total_tokens, 8);
    assert_eq!(stored.response_time_ms, Some(45));
    assert_eq!(stored.user_id.as_deref(), Some("user-usage-sync-123"));

    gateway_handle.abort();
    execution_runtime_handle.abort();
    upstream_handle.abort();
}

#[test]
fn gateway_records_active_usage_before_execution_runtime_sync_result_arrives() {
    run_async_test_on_large_stack(
        "gateway_records_active_usage_before_execution_runtime_sync_result_arrives",
        gateway_records_active_usage_before_execution_runtime_sync_result_arrives_impl(),
    );
}

async fn gateway_records_active_usage_before_execution_runtime_sync_result_arrives_impl() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let execution_request_started = Arc::new(tokio::sync::Notify::new());
    let allow_execution_response = Arc::new(tokio::sync::Notify::new());

    let upstream = Router::new().route(
        "/api/internal/gateway/report-sync",
        any(|_request: Request| async move { Json(json!({"ok": true})) }),
    );

    let execution_runtime = Router::new().route(
        "/v1/execute/sync",
        any({
            let execution_request_started = Arc::clone(&execution_request_started);
            let allow_execution_response = Arc::clone(&allow_execution_response);
            move |_request: Request| {
                let execution_request_started = Arc::clone(&execution_request_started);
                let allow_execution_response = Arc::clone(&allow_execution_response);
                async move {
                    execution_request_started.notify_one();
                    allow_execution_response.notified().await;
                    Json(json!({
                        "request_id": "req-usage-sync-pending-123",
                        "status_code": 200,
                        "headers": {
                            "content-type": "application/json"
                        },
                        "body": {
                            "json_body": {
                                "id": "chatcmpl-usage-sync-pending-123",
                                "usage": {
                                    "input_tokens": 3,
                                    "output_tokens": 5,
                                    "total_tokens": 8
                                }
                            }
                        },
                        "telemetry": {
                            "elapsed_ms": 45
                        }
                    }))
                }
            }
        }),
    );

    let auth_repository = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed(vec![(
        Some(hash_api_key("sk-client-openai-usage-sync-pending")),
        sample_local_openai_auth_snapshot(
            "api-key-usage-sync-pending-123",
            "user-usage-sync-pending-123",
        ),
    )]));
    let candidate_selection_repository =
        Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(vec![
            sample_local_openai_candidate_row(),
        ]));
    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_local_openai_provider()],
        vec![sample_local_openai_endpoint()],
        vec![sample_local_openai_key()],
    ));

    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let (execution_runtime_url, execution_runtime_handle) = start_server(execution_runtime).await;
    let gateway_state =
        build_state_with_execution_runtime_override(execution_runtime_url)
            .with_data_state_for_tests(
                GatewayDataState::with_auth_candidate_selection_provider_catalog_request_candidates_and_usage_for_tests(
                    auth_repository,
                    candidate_selection_repository,
                    provider_catalog_repository,
                    Arc::clone(&request_candidate_repository),
                    Arc::clone(&usage_repository),
                    DEVELOPMENT_ENCRYPTION_KEY,
                ),
            )
            .with_usage_runtime_for_tests(UsageRuntimeConfig {
                enabled: true,
                ..UsageRuntimeConfig::default()
            });
    let gateway = build_router_with_state(gateway_state);
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let request_task = tokio::spawn({
        let gateway_url = gateway_url.clone();
        async move {
            let response = reqwest::Client::new()
                .post(format!("{gateway_url}/v1/chat/completions"))
                .header(http::header::CONTENT_TYPE, "application/json")
                .header(
                    http::header::AUTHORIZATION,
                    "Bearer sk-client-openai-usage-sync-pending",
                )
                .header(TRACE_ID_HEADER, "req-usage-sync-pending-123")
                .body("{\"model\":\"gpt-5\",\"messages\":[]}")
                .send()
                .await
                .expect("request should succeed");
            let status = response.status();
            let body = response.text().await.expect("body should read");
            (status, body)
        }
    });

    execution_request_started.notified().await;

    let mut active = None;
    for _ in 0..50 {
        active = usage_repository
            .find_by_request_id("req-usage-sync-pending-123")
            .await
            .expect("usage lookup should succeed");
        if active
            .as_ref()
            .is_some_and(|stored| stored.status == "streaming")
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let active = active.expect("active usage should be recorded before sync result resolves");
    assert_eq!(active.status, "streaming");
    assert_eq!(active.billing_status, "pending");
    assert_eq!(active.status_code, None);
    assert_eq!(active.first_byte_time_ms, None);
    assert_eq!(active.response_time_ms, None);

    allow_execution_response.notify_one();

    let (status, _body) = request_task.await.expect("request task should join");
    assert_eq!(status, StatusCode::OK);

    let mut stored = None;
    for _ in 0..50 {
        stored = usage_repository
            .find_by_request_id("req-usage-sync-pending-123")
            .await
            .expect("usage lookup should succeed");
        if stored.as_ref().is_some_and(|row| row.status == "completed") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let stored = stored.expect("usage should be finalized");
    assert_eq!(stored.status, "completed");
    assert_eq!(stored.response_time_ms, Some(45));

    gateway_handle.abort();
    execution_runtime_handle.abort();
    upstream_handle.abort();
}

#[test]
fn gateway_keeps_active_sync_usage_lightweight_for_large_request_body() {
    run_async_test_on_large_stack(
        "gateway_keeps_active_sync_usage_lightweight_for_large_request_body",
        gateway_keeps_active_sync_usage_lightweight_for_large_request_body_impl(),
    );
}

async fn gateway_keeps_active_sync_usage_lightweight_for_large_request_body_impl() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let execution_request_started = Arc::new(tokio::sync::Notify::new());
    let allow_execution_response = Arc::new(tokio::sync::Notify::new());

    let upstream = Router::new().route(
        "/api/internal/gateway/report-sync",
        any(|_request: Request| async move { Json(json!({"ok": true})) }),
    );

    let execution_runtime = Router::new().route(
        "/v1/execute/sync",
        any({
            let execution_request_started = Arc::clone(&execution_request_started);
            let allow_execution_response = Arc::clone(&allow_execution_response);
            move |_request: Request| {
                let execution_request_started = Arc::clone(&execution_request_started);
                let allow_execution_response = Arc::clone(&allow_execution_response);
                async move {
                    execution_request_started.notify_one();
                    allow_execution_response.notified().await;
                    Json(json!({
                        "request_id": "req-usage-sync-large-pending-123",
                        "status_code": 200,
                        "headers": {
                            "content-type": "application/json"
                        },
                        "body": {
                            "json_body": {
                                "id": "chatcmpl-usage-sync-large-pending-123",
                                "usage": {
                                    "input_tokens": 3,
                                    "output_tokens": 5,
                                    "total_tokens": 8
                                }
                            }
                        },
                        "telemetry": {
                            "elapsed_ms": 45
                        }
                    }))
                }
            }
        }),
    );

    let auth_repository = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed(vec![(
        Some(hash_api_key("sk-client-openai-usage-sync-large-pending")),
        sample_local_openai_auth_snapshot(
            "api-key-usage-sync-large-pending-123",
            "user-usage-sync-large-pending-123",
        ),
    )]));
    let candidate_selection_repository =
        Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(vec![
            sample_local_openai_candidate_row(),
        ]));
    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_local_openai_provider()],
        vec![sample_local_openai_endpoint()],
        vec![sample_local_openai_key()],
    ));

    let (_upstream_url, upstream_handle) = start_server(upstream).await;
    let (execution_runtime_url, execution_runtime_handle) = start_server(execution_runtime).await;
    let gateway_state = build_state_with_execution_runtime_override(execution_runtime_url)
        .with_data_state_for_tests(
            GatewayDataState::with_auth_candidate_selection_provider_catalog_request_candidates_and_usage_for_tests(
                auth_repository,
                candidate_selection_repository,
                provider_catalog_repository,
                Arc::clone(&request_candidate_repository),
                Arc::clone(&usage_repository),
                DEVELOPMENT_ENCRYPTION_KEY,
            ),
        )
        .with_usage_runtime_for_tests(UsageRuntimeConfig {
            enabled: true,
            ..UsageRuntimeConfig::default()
        });
    let gateway = build_router_with_state(gateway_state);
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let request_task = tokio::spawn({
        let gateway_url = gateway_url.clone();
        async move {
            let response = reqwest::Client::new()
                .post(format!("{gateway_url}/v1/chat/completions"))
                .header(http::header::CONTENT_TYPE, "application/json")
                .header(
                    http::header::AUTHORIZATION,
                    "Bearer sk-client-openai-usage-sync-large-pending",
                )
                .header(TRACE_ID_HEADER, "req-usage-sync-large-pending-123")
                .body(large_request_body(false))
                .send()
                .await
                .expect("request should succeed");
            let status = response.status();
            let body = response.text().await.expect("body should read");
            (status, body)
        }
    });

    execution_request_started.notified().await;

    let mut active = None;
    for _ in 0..50 {
        active = usage_repository
            .find_by_request_id("req-usage-sync-large-pending-123")
            .await
            .expect("usage lookup should succeed");
        if active
            .as_ref()
            .is_some_and(|stored| stored.status == "streaming")
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let active = active.expect("active usage should be recorded before sync result resolves");
    assert_eq!(active.status, "streaming");
    assert!(active.request_headers.is_none());
    assert!(active.request_body.is_none());
    assert!(active.provider_request_headers.is_none());
    assert!(active.provider_request_body.is_none());
    assert!(active.response_headers.is_none());
    assert!(active.client_response_headers.is_none());

    allow_execution_response.notify_one();

    let (status, _body) = request_task.await.expect("request task should join");
    assert_eq!(status, StatusCode::OK);

    gateway_handle.abort();
    execution_runtime_handle.abort();
    upstream_handle.abort();
}

async fn gateway_records_usage_for_execution_runtime_stream_when_runtime_enabled() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());

    let upstream = Router::new()
        .route(
            "/api/internal/gateway/plan-stream",
            any(|_request: Request| async move {
                Json(json!({
                    "action": "execution_runtime_stream",
                    "plan_kind": "openai_chat_stream",
                    "plan": {
                        "request_id": "req-usage-stream-123",
                        "provider_name": "openai",
                        "provider_id": "provider-usage-stream-123",
                        "endpoint_id": "endpoint-usage-stream-123",
                        "key_id": "key-usage-stream-123",
                        "method": "POST",
                        "url": "https://api.openai.example/v1/chat/completions",
                        "headers": {
                            "authorization": "Bearer upstream-key",
                            "content-type": "application/json"
                        },
                        "body": {
                            "json_body": {
                                "model": "gpt-5",
                                "messages": [],
                                "stream": true
                            }
                        },
                        "stream": true,
                        "client_api_format": "openai:chat",
                        "provider_api_format": "openai:chat",
                        "model_name": "gpt-5"
                    },
                    "report_kind": "openai_chat_stream_success",
                    "report_context": {
                        "user_id": "user-usage-stream-123",
                        "api_key_id": "api-key-usage-stream-123",
                        "provider_name": "openai",
                        "provider_id": "provider-usage-stream-123",
                        "endpoint_id": "endpoint-usage-stream-123",
                        "key_id": "key-usage-stream-123",
                        "client_api_format": "openai:chat",
                        "provider_api_format": "openai:chat",
                        "model": "gpt-5",
                        "mapped_model": "gpt-5"
                    }
                }))
            }),
        )
        .route(
            "/api/internal/gateway/report-stream",
            any(|_request: Request| async move { Json(json!({"ok": true})) }),
        );

    let execution_runtime = Router::new().route(
        "/v1/execute/stream",
        any(|_request: Request| async move {
            let frames = concat!(
                "{\"type\":\"headers\",\"payload\":{\"kind\":\"headers\",\"status_code\":200,\"headers\":{\"content-type\":\"text/event-stream\"}}}\n",
                "{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"data: {\\\"id\\\":\\\"chatcmpl-usage-stream-123\\\",\\\"choices\\\":[{\\\"index\\\":0,\\\"delta\\\":{\\\"content\\\":\\\"hello\\\"}}],\\\"usage\\\":{\\\"input_tokens\\\":2,\\\"output_tokens\\\":4,\\\"total_tokens\\\":6}}\\n\\n\"}}\n",
                "{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"data: [DONE]\\n\\n\"}}\n",
                "{\"type\":\"telemetry\",\"payload\":{\"kind\":\"telemetry\",\"telemetry\":{\"elapsed_ms\":51,\"ttfb_ms\":19}}}\n",
                "{\"type\":\"eof\",\"payload\":{\"kind\":\"eof\"}}\n"
            );
            let mut response = Response::builder()
                .status(StatusCode::OK)
                .body(Body::from(frames))
                .expect("response should build");
            response.headers_mut().insert(
                http::header::CONTENT_TYPE,
                HeaderValue::from_static("application/x-ndjson"),
            );
            response
        }),
    );

    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let (execution_runtime_url, execution_runtime_handle) = start_server(execution_runtime).await;
    let gateway_state = build_state_with_execution_runtime_override(execution_runtime_url)
        .with_usage_data_repository_for_tests(usage_repository.clone())
        .with_usage_runtime_for_tests(UsageRuntimeConfig {
            enabled: true,
            ..UsageRuntimeConfig::default()
        });
    let gateway = build_router_with_state(gateway_state);
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let response = reqwest::Client::new()
        .post(format!("{gateway_url}/v1/chat/completions"))
        .header(http::header::CONTENT_TYPE, "application/json")
        .body("{\"model\":\"gpt-5\",\"messages\":[],\"stream\":true}")
        .send()
        .await
        .expect("request should succeed");

    assert_eq!(response.status(), StatusCode::OK);
    let _ = response.text().await.expect("stream body should read");

    let mut stored = None;
    for _ in 0..50 {
        stored = usage_repository
            .find_by_request_id("req-usage-stream-123")
            .await
            .expect("usage lookup should succeed");
        if stored.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let stored = stored.expect("usage should be recorded");
    assert_eq!(stored.status, "completed");
    assert_eq!(stored.billing_status, "pending");
    assert_eq!(stored.total_tokens, 6);
    assert!(stored.first_byte_time_ms.is_some());
    assert!(stored.response_time_ms >= stored.first_byte_time_ms);
    assert_eq!(stored.is_stream, true);

    gateway_handle.abort();
    execution_runtime_handle.abort();
    upstream_handle.abort();
}

#[test]
fn gateway_records_pending_usage_before_execution_runtime_stream_headers_arrive() {
    run_async_test_on_large_stack(
        "gateway_records_pending_usage_before_execution_runtime_stream_headers_arrive",
        gateway_records_pending_usage_before_execution_runtime_stream_headers_arrive_impl(),
    );
}

async fn gateway_records_pending_usage_before_execution_runtime_stream_headers_arrive_impl() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let execution_request_started = Arc::new(tokio::sync::Notify::new());
    let allow_execution_response = Arc::new(tokio::sync::Notify::new());

    let upstream = Router::new().route(
        "/api/internal/gateway/report-stream",
        any(|_request: Request| async move { Json(json!({"ok": true})) }),
    );

    let execution_runtime = Router::new().route(
        "/v1/execute/stream",
        any({
            let execution_request_started = Arc::clone(&execution_request_started);
            let allow_execution_response = Arc::clone(&allow_execution_response);
            move |_request: Request| {
                let execution_request_started = Arc::clone(&execution_request_started);
                let allow_execution_response = Arc::clone(&allow_execution_response);
                async move {
                    execution_request_started.notify_one();
                    allow_execution_response.notified().await;
                    let frames = concat!(
                        "{\"type\":\"headers\",\"payload\":{\"kind\":\"headers\",\"status_code\":200,\"headers\":{\"content-type\":\"text/event-stream\"}}}\n",
                        "{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"data: {\\\"id\\\":\\\"chatcmpl-usage-stream-pending-123\\\",\\\"choices\\\":[{\\\"index\\\":0,\\\"delta\\\":{\\\"content\\\":\\\"hello\\\"}}],\\\"usage\\\":{\\\"input_tokens\\\":2,\\\"output_tokens\\\":4,\\\"total_tokens\\\":6}}\\n\\n\"}}\n",
                        "{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"data: [DONE]\\n\\n\"}}\n",
                        "{\"type\":\"telemetry\",\"payload\":{\"kind\":\"telemetry\",\"telemetry\":{\"elapsed_ms\":51,\"ttfb_ms\":19}}}\n",
                        "{\"type\":\"eof\",\"payload\":{\"kind\":\"eof\"}}\n"
                    );
                    let mut response = Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(frames))
                        .expect("response should build");
                    response.headers_mut().insert(
                        http::header::CONTENT_TYPE,
                        HeaderValue::from_static("application/x-ndjson"),
                    );
                    response
                }
            }
        }),
    );

    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let (execution_runtime_url, execution_runtime_handle) = start_server(execution_runtime).await;
    let auth_repository = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed(vec![(
        Some(hash_api_key("sk-client-openai-stream-pending")),
        sample_local_openai_auth_snapshot(
            "api-key-usage-stream-pending-123",
            "user-usage-stream-pending-123",
        ),
    )]));
    let candidate_selection_repository =
        Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(vec![
            sample_local_openai_candidate_row(),
        ]));
    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_local_openai_provider()],
        vec![sample_local_openai_endpoint()],
        vec![sample_local_openai_key()],
    ));
    let gateway_state = build_state_with_execution_runtime_override(execution_runtime_url)
        .with_data_state_for_tests(
            GatewayDataState::with_auth_candidate_selection_provider_catalog_request_candidates_and_usage_for_tests(
                auth_repository,
                candidate_selection_repository,
                provider_catalog_repository,
                Arc::clone(&request_candidate_repository),
                usage_repository.clone(),
                DEVELOPMENT_ENCRYPTION_KEY,
            ),
        )
        .with_usage_runtime_for_tests(UsageRuntimeConfig {
            enabled: true,
            ..UsageRuntimeConfig::default()
        });
    let gateway = build_router_with_state(gateway_state);
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let request_task = tokio::spawn({
        let gateway_url = gateway_url.clone();
        async move {
            let response = reqwest::Client::new()
                .post(format!("{gateway_url}/v1/chat/completions"))
                .header(http::header::CONTENT_TYPE, "application/json")
                .header(
                    http::header::AUTHORIZATION,
                    "Bearer sk-client-openai-stream-pending",
                )
                .header(TRACE_ID_HEADER, "req-usage-stream-pending-123")
                .body("{\"model\":\"gpt-5\",\"messages\":[],\"stream\":true}")
                .send()
                .await
                .expect("request should succeed");
            let status = response.status();
            let body = response.text().await.expect("stream body should read");
            (status, body)
        }
    });

    execution_request_started.notified().await;

    let mut pending = None;
    for _ in 0..50 {
        pending = usage_repository
            .find_by_request_id("req-usage-stream-pending-123")
            .await
            .expect("usage lookup should succeed");
        if pending
            .as_ref()
            .is_some_and(|stored| stored.status == "pending")
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let pending = pending.expect("pending usage should be recorded before stream headers arrive");
    assert_eq!(pending.status, "pending");
    assert_eq!(pending.billing_status, "pending");
    assert_eq!(pending.first_byte_time_ms, None);
    assert_eq!(pending.response_time_ms, None);

    allow_execution_response.notify_one();

    let (status, _body) = request_task.await.expect("request task should join");
    assert_eq!(status, StatusCode::OK);

    let mut stored = None;
    for _ in 0..50 {
        stored = usage_repository
            .find_by_request_id("req-usage-stream-pending-123")
            .await
            .expect("usage lookup should succeed");
        if stored.as_ref().is_some_and(|row| row.status == "completed") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let stored = stored.expect("usage should be finalized");
    assert_eq!(stored.status, "completed");
    assert!(stored.first_byte_time_ms.is_some());
    assert!(stored.response_time_ms >= stored.first_byte_time_ms);

    gateway_handle.abort();
    execution_runtime_handle.abort();
    upstream_handle.abort();
}

#[test]
fn gateway_keeps_pending_stream_usage_lightweight_for_large_request_body() {
    run_async_test_on_large_stack(
        "gateway_keeps_pending_stream_usage_lightweight_for_large_request_body",
        gateway_keeps_pending_stream_usage_lightweight_for_large_request_body_impl(),
    );
}

async fn gateway_keeps_pending_stream_usage_lightweight_for_large_request_body_impl() {
    let usage_repository = Arc::new(InMemoryUsageReadRepository::default());
    let request_candidate_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let execution_request_started = Arc::new(tokio::sync::Notify::new());
    let allow_execution_response = Arc::new(tokio::sync::Notify::new());

    let upstream = Router::new().route(
        "/api/internal/gateway/report-stream",
        any(|_request: Request| async move { Json(json!({"ok": true})) }),
    );

    let execution_runtime = Router::new().route(
        "/v1/execute/stream",
        any({
            let execution_request_started = Arc::clone(&execution_request_started);
            let allow_execution_response = Arc::clone(&allow_execution_response);
            move |_request: Request| {
                let execution_request_started = Arc::clone(&execution_request_started);
                let allow_execution_response = Arc::clone(&allow_execution_response);
                async move {
                    execution_request_started.notify_one();
                    allow_execution_response.notified().await;
                    let frames = concat!(
                        "{\"type\":\"headers\",\"payload\":{\"kind\":\"headers\",\"status_code\":200,\"headers\":{\"content-type\":\"text/event-stream\"}}}\n",
                        "{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"data: {\\\"id\\\":\\\"chatcmpl-usage-stream-large-pending-123\\\",\\\"usage\\\":{\\\"input_tokens\\\":2,\\\"output_tokens\\\":4,\\\"total_tokens\\\":6}}\\n\\n\"}}\n",
                        "{\"type\":\"data\",\"payload\":{\"kind\":\"data\",\"text\":\"data: [DONE]\\n\\n\"}}\n",
                        "{\"type\":\"telemetry\",\"payload\":{\"kind\":\"telemetry\",\"telemetry\":{\"elapsed_ms\":51,\"ttfb_ms\":19}}}\n",
                        "{\"type\":\"eof\",\"payload\":{\"kind\":\"eof\"}}\n"
                    );
                    let mut response = Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::from(frames))
                        .expect("response should build");
                    response.headers_mut().insert(
                        http::header::CONTENT_TYPE,
                        HeaderValue::from_static("application/x-ndjson"),
                    );
                    response
                }
            }
        }),
    );

    let auth_repository = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed(vec![(
        Some(hash_api_key("sk-client-openai-stream-large-pending")),
        sample_local_openai_auth_snapshot(
            "api-key-usage-stream-large-pending-123",
            "user-usage-stream-large-pending-123",
        ),
    )]));
    let candidate_selection_repository =
        Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(vec![
            sample_local_openai_candidate_row(),
        ]));
    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_local_openai_provider()],
        vec![sample_local_openai_endpoint()],
        vec![sample_local_openai_key()],
    ));
    let (_upstream_url, upstream_handle) = start_server(upstream).await;
    let (execution_runtime_url, execution_runtime_handle) = start_server(execution_runtime).await;
    let gateway_state = build_state_with_execution_runtime_override(execution_runtime_url)
        .with_data_state_for_tests(
            GatewayDataState::with_auth_candidate_selection_provider_catalog_request_candidates_and_usage_for_tests(
                auth_repository,
                candidate_selection_repository,
                provider_catalog_repository,
                Arc::clone(&request_candidate_repository),
                usage_repository.clone(),
                DEVELOPMENT_ENCRYPTION_KEY,
            ),
        )
        .with_usage_runtime_for_tests(UsageRuntimeConfig {
            enabled: true,
            ..UsageRuntimeConfig::default()
        });
    let gateway = build_router_with_state(gateway_state);
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let request_task = tokio::spawn({
        let gateway_url = gateway_url.clone();
        async move {
            let response = reqwest::Client::new()
                .post(format!("{gateway_url}/v1/chat/completions"))
                .header(http::header::CONTENT_TYPE, "application/json")
                .header(
                    http::header::AUTHORIZATION,
                    "Bearer sk-client-openai-stream-large-pending",
                )
                .header(TRACE_ID_HEADER, "req-usage-stream-large-pending-123")
                .body(large_request_body(true))
                .send()
                .await
                .expect("request should succeed");
            let status = response.status();
            let body = response.text().await.expect("stream body should read");
            (status, body)
        }
    });

    execution_request_started.notified().await;

    let mut pending = None;
    for _ in 0..50 {
        pending = usage_repository
            .find_by_request_id("req-usage-stream-large-pending-123")
            .await
            .expect("usage lookup should succeed");
        if pending
            .as_ref()
            .is_some_and(|stored| stored.status == "pending")
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let pending = pending.expect("pending usage should be recorded before stream headers arrive");
    assert_eq!(pending.status, "pending");
    assert!(pending.request_headers.is_none());
    assert!(pending.request_body.is_none());
    assert!(pending.provider_request_headers.is_none());
    assert!(pending.provider_request_body.is_none());
    assert!(pending.response_headers.is_none());
    assert!(pending.client_response_headers.is_none());

    allow_execution_response.notify_one();

    let (status, _body) = request_task.await.expect("request task should join");
    assert_eq!(status, StatusCode::OK);

    gateway_handle.abort();
    execution_runtime_handle.abort();
    upstream_handle.abort();
}

#[test]
fn provider_plugin_test_and_public_requests_use_same_target() {
    crate::tests::run_async_test_on_large_stack(
        "provider_plugin_test_and_public_requests_use_same_target",
        32 * 1024 * 1024,
        || async {
            use crate::api::constants::{
                GATEWAY_HEADER, TRUSTED_ADMIN_SESSION_ID_HEADER, TRUSTED_ADMIN_USER_ID_HEADER,
                TRUSTED_ADMIN_USER_ROLE_HEADER,
            };
            let hits = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
            let make_target = |label: &'static str| {
                let hits = hits.clone();
                Router::new().fallback(any(move |request: Request| {
                    let hits = hits.clone();
                    async move {
                        hits.lock().unwrap().push(format!("{} {}", label, request.uri().path()));
                        Json(json!({
                            "id":"chatcmpl-probe", "object":"chat.completion", "model":"gpt-5-upstream",
                            "choices":[{"index":0,"message":{"role":"assistant","content":label},"finish_reason":"stop"}],
                            "usage":{"prompt_tokens":2,"completion_tokens":3,"total_tokens":5}
                        }))
                    }
                }))
            };
            let (upstream_url, upstream_handle) = start_server(make_target("upstream")).await;
            let (plugin_url, plugin_handle) = start_server(make_target("plugin")).await;
            let _host = crate::providers::plugins::test_host(
                &url::Url::parse(&plugin_url).unwrap(),
                "test-plugin",
            )
            .await;
            let auth = Arc::new(InMemoryAuthApiKeySnapshotRepository::seed(vec![(
                Some(hash_api_key("sk-client-openai-usage-sync")),
                sample_local_openai_auth_snapshot("api-key-usage-sync-123", "user-usage-sync-123"),
            )]));
            let candidates = Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(vec![
                sample_local_openai_candidate_row(),
            ]));
            let mut provider = sample_local_openai_provider();
            provider.config = Some(json!({"provider_plugin_id":"sample"}));
            let mut endpoint = sample_local_openai_endpoint();
            endpoint.base_url = format!("{upstream_url}/v1");
            let catalog = Arc::new(InMemoryProviderCatalogReadRepository::seed(
                vec![provider],
                vec![endpoint],
                vec![sample_local_openai_key()],
            ));
            let data = GatewayDataState::with_auth_candidate_selection_provider_catalog_request_candidates_and_usage_for_tests(
                auth,
                candidates,
                catalog,
                Arc::new(InMemoryRequestCandidateRepository::default()),
                Arc::new(InMemoryUsageReadRepository::default()),
                DEVELOPMENT_ENCRYPTION_KEY,
            );
            let gateway_state = crate::AppState::new()
                .unwrap()
                .with_data_state_for_tests(data);
            let (gateway_url, gateway_handle) =
                start_server(build_router_with_state(gateway_state)).await;
            let client = reqwest::Client::new();
            let expected = "plugin /v1/plugins/sample/proxy/openai:chat";
            for route in ["test-model", "test-model-failover"] {
                let admin = client
                    .post(format!("{gateway_url}/api/admin/provider-query/{route}"))
                    .header(GATEWAY_HEADER, "rust-phase3b")
                    .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
                    .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
                    .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
                    .json(&json!({
                        "provider_id": "provider-openai-usage-local-1", "model": "gpt-5",
                        "api_format": "openai:chat", "failover_models": ["gpt-5"]
                    }))
                    .send()
                    .await
                    .unwrap();
                let admin_status = admin.status();
                let admin_payload: serde_json::Value = admin.json().await.unwrap();
                assert!(admin_status.is_success(), "{route}: {admin_payload}");
                assert_eq!(admin_payload["success"], true, "{route}: {admin_payload}");
                assert_eq!(&*hits.lock().unwrap(), &[expected], "{route}");
                hits.lock().unwrap().clear();
            }
            let api = client
                .post(format!("{gateway_url}/v1/chat/completions"))
                .header(http::header::AUTHORIZATION, "Bearer sk-client-openai-usage-sync")
                .json(&json!({
                    "model": "gpt-5", "messages": [{"role": "user", "content": "hi"}], "stream": false
                }))
                .send()
                .await
                .unwrap();
            let api_status = api.status();
            let api_payload = api.text().await.unwrap();
            assert!(api_status.is_success(), "{api_payload}");
            assert_eq!(&*hits.lock().unwrap(), &[expected]);
            gateway_handle.abort();
            upstream_handle.abort();
            plugin_handle.abort();
        },
    );
}
