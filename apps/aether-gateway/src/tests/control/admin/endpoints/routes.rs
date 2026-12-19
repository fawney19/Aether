use std::sync::{Arc, Mutex};

use aether_data_contracts::repository::provider_catalog::ProviderCatalogReadRepository;
use aether_data_runtime::repository::provider_catalog::InMemoryProviderCatalogReadRepository;
use axum::body::Body;
use axum::routing::any;
use axum::{extract::Request, Router};
use http::StatusCode;
use serde_json::json;

use super::super::super::{
    build_router_with_state, sample_bound_key as sample_key, sample_endpoint, sample_provider,
    start_server, AppState,
};
use crate::api::constants::{
    GATEWAY_HEADER, TRUSTED_ADMIN_SESSION_ID_HEADER, TRUSTED_ADMIN_USER_ID_HEADER,
    TRUSTED_ADMIN_USER_ROLE_HEADER,
};
use crate::data::GatewayDataState;

const ADMIN_ENDPOINTS_DATA_UNAVAILABLE_DETAIL: &str = "Admin endpoint data unavailable";

#[tokio::test]
async fn gateway_returns_service_unavailable_for_admin_provider_endpoints_when_catalog_reader_unavailable(
) {
    let upstream_hits = Arc::new(Mutex::new(0usize));
    let upstream_hits_clone = Arc::clone(&upstream_hits);
    let upstream = Router::new().route(
        "/api/admin/endpoints/providers/provider-openai/endpoints",
        any(move |_request: Request| {
            let upstream_hits_inner = Arc::clone(&upstream_hits_clone);
            async move {
                *upstream_hits_inner.lock().expect("mutex should lock") += 1;
                (StatusCode::OK, Body::from("unexpected upstream hit"))
            }
        }),
    );

    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let gateway = build_router_with_state(AppState::new().expect("gateway should build"));
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let response = reqwest::Client::new()
        .get(format!(
            "{gateway_url}/api/admin/endpoints/providers/provider-openai/endpoints?skip=0&limit=50"
        ))
        .header(crate::api::constants::GATEWAY_HEADER, "rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
        .send()
        .await
        .expect("request should succeed");

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let payload: serde_json::Value = response.json().await.expect("json body should parse");
    assert_eq!(payload["detail"], ADMIN_ENDPOINTS_DATA_UNAVAILABLE_DETAIL);
    assert_eq!(*upstream_hits.lock().expect("mutex should lock"), 0);

    gateway_handle.abort();
    upstream_handle.abort();
}

#[tokio::test]
async fn gateway_handles_admin_provider_endpoints_locally_with_trusted_admin_principal() {
    let upstream_hits = Arc::new(Mutex::new(0usize));
    let upstream_hits_clone = Arc::clone(&upstream_hits);
    let upstream = Router::new().route(
        "/api/admin/endpoints/providers/provider-openai/endpoints",
        any(move |_request: Request| {
            let upstream_hits_inner = Arc::clone(&upstream_hits_clone);
            async move {
                *upstream_hits_inner.lock().expect("mutex should lock") += 1;
                (StatusCode::OK, Body::from("unexpected upstream hit"))
            }
        }),
    );

    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_provider("provider-openai", "openai", 10)],
        vec![
            sample_endpoint(
                "endpoint-openai-chat",
                "provider-openai",
                "openai:chat",
                "https://api.openai.example",
            )
            .with_timestamps(Some(1_711_000_000), Some(1_711_000_100)),
            sample_endpoint(
                "endpoint-openai-embed",
                "provider-openai",
                "openai:embedding",
                "https://api.openai.example",
            )
            .with_timestamps(Some(1_710_000_000), Some(1_710_000_100)),
        ],
        vec![
            sample_key(
                "key-openai-a",
                "provider-openai",
                "openai:chat",
                "sk-test-a",
            ),
            sample_key(
                "key-openai-b",
                "provider-openai",
                "openai:chat",
                "sk-test-b",
            ),
        ],
    ));

    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let gateway = build_router_with_state(
        AppState::new()
            .expect("gateway should build")
            .with_data_state_for_tests(GatewayDataState::with_provider_catalog_reader_for_tests(
                provider_catalog_repository,
            )),
    );
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let response = reqwest::Client::new()
        .get(format!(
            "{gateway_url}/api/admin/endpoints/providers/provider-openai/endpoints?skip=0&limit=50"
        ))
        .header(crate::api::constants::GATEWAY_HEADER, "rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
        .send()
        .await
        .expect("request should succeed");

    assert_eq!(response.status(), StatusCode::OK);
    let payload: serde_json::Value = response.json().await.expect("json body should parse");
    let items = payload.as_array().expect("payload should be an array");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], "endpoint-openai-chat");
    assert_eq!(items[0]["provider_name"], "openai");
    assert_eq!(items[0]["api_format"], "openai:chat");
    assert_eq!(items[0]["total_keys"], 2);
    assert_eq!(items[0]["active_keys"], 2);
    assert_eq!(items[1]["id"], "endpoint-openai-embed");
    assert_eq!(items[1]["total_keys"], 0);
    assert_eq!(*upstream_hits.lock().expect("mutex should lock"), 0);

    gateway_handle.abort();
    upstream_handle.abort();
}

#[tokio::test]
async fn gateway_counts_fixed_provider_oauth_keys_for_inherited_endpoint_formats() {
    let mut codex_provider = sample_provider("provider-codex", "codex", 10);
    codex_provider.provider_type = "codex".to_string();
    let mut chatgpt_web_provider = sample_provider("provider-chatgpt-web", "chatgpt_web", 20);
    chatgpt_web_provider.provider_type = "chatgpt_web".to_string();

    let mut codex_key = sample_key(
        "key-codex-oauth",
        "provider-codex",
        "openai:responses:compact",
        "oauth-token",
    );
    codex_key.auth_type = "oauth".to_string();
    codex_key.api_formats = Some(json!(["legacy:mismatch"]));

    let mut chatgpt_web_key = sample_key(
        "key-chatgpt-web-oauth",
        "provider-chatgpt-web",
        "openai:image",
        "oauth-token",
    );
    chatgpt_web_key.auth_type = "oauth".to_string();
    chatgpt_web_key.api_formats = Some(json!(["legacy:mismatch"]));

    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![codex_provider, chatgpt_web_provider],
        vec![
            sample_endpoint(
                "endpoint-codex-compact",
                "provider-codex",
                "openai:responses:compact",
                "https://chatgpt.com/backend-api/codex",
            ),
            sample_endpoint(
                "endpoint-codex-image",
                "provider-codex",
                "openai:image",
                "https://chatgpt.com/backend-api/codex",
            ),
            sample_endpoint(
                "endpoint-chatgpt-web-image",
                "provider-chatgpt-web",
                "openai:image",
                "https://chatgpt.com",
            ),
        ],
        vec![codex_key, chatgpt_web_key],
    ));

    let gateway = build_router_with_state(
        AppState::new()
            .expect("gateway should build")
            .with_data_state_for_tests(GatewayDataState::with_provider_catalog_reader_for_tests(
                provider_catalog_repository,
            )),
    );
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let client = reqwest::Client::new();
    let codex_response = client
        .get(format!(
            "{gateway_url}/api/admin/endpoints/providers/provider-codex/endpoints?skip=0&limit=50"
        ))
        .header(GATEWAY_HEADER, "rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
        .send()
        .await
        .expect("request should succeed");
    assert_eq!(codex_response.status(), StatusCode::OK);
    let codex_payload: serde_json::Value = codex_response.json().await.expect("json should parse");
    let codex_items = codex_payload
        .as_array()
        .expect("payload should be an array");
    for api_format in ["openai:responses:compact", "openai:image"] {
        let endpoint = codex_items
            .iter()
            .find(|item| item["api_format"] == api_format)
            .expect("endpoint should exist");
        assert_eq!(endpoint["total_keys"], 1);
        assert_eq!(endpoint["active_keys"], 1);
    }

    let chatgpt_web_response = client
        .get(format!(
            "{gateway_url}/api/admin/endpoints/providers/provider-chatgpt-web/endpoints?skip=0&limit=50"
        ))
        .header(GATEWAY_HEADER, "rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
        .send()
        .await
        .expect("request should succeed");
    assert_eq!(chatgpt_web_response.status(), StatusCode::OK);
    let chatgpt_web_payload: serde_json::Value = chatgpt_web_response
        .json()
        .await
        .expect("json should parse");
    let chatgpt_web_items = chatgpt_web_payload
        .as_array()
        .expect("payload should be an array");
    let chatgpt_web_image = chatgpt_web_items
        .iter()
        .find(|item| item["api_format"] == "openai:image")
        .expect("image endpoint should exist");
    assert_eq!(chatgpt_web_image["total_keys"], 1);
    assert_eq!(chatgpt_web_image["active_keys"], 1);

    gateway_handle.abort();
}

#[tokio::test]
async fn gateway_counts_keys_with_null_api_formats_for_each_fixed_provider_endpoint() {
    let upstream_hits = Arc::new(Mutex::new(0usize));
    let upstream_hits_clone = Arc::clone(&upstream_hits);
    let upstream = Router::new().route(
        "/api/admin/endpoints/providers/provider-codex/endpoints",
        any(move |_request: Request| {
            let upstream_hits_inner = Arc::clone(&upstream_hits_clone);
            async move {
                *upstream_hits_inner.lock().expect("mutex should lock") += 1;
                (StatusCode::OK, Body::from("unexpected upstream hit"))
            }
        }),
    );

    let mut inherited_key = sample_key(
        "key-codex-oauth",
        "provider-codex",
        "openai:responses",
        "codex-token",
    );
    inherited_key.auth_type = "oauth".to_string();
    inherited_key.api_formats = None;

    let mut provider = sample_provider("provider-codex", "codex", 10);
    provider.provider_type = "codex".to_string();
    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider],
        vec![
            sample_endpoint(
                "endpoint-codex-responses",
                "provider-codex",
                "openai:responses",
                "https://chatgpt.com/backend-api/codex",
            )
            .with_timestamps(Some(1_711_000_000), Some(1_711_000_100)),
            sample_endpoint(
                "endpoint-codex-image",
                "provider-codex",
                "openai:image",
                "https://chatgpt.com/backend-api/codex",
            )
            .with_timestamps(Some(1_710_000_000), Some(1_710_000_100)),
        ],
        vec![inherited_key],
    ));

    let (_, upstream_handle) = start_server(upstream).await;
    let gateway = build_router_with_state(
        AppState::new()
            .expect("gateway should build")
            .with_data_state_for_tests(GatewayDataState::with_provider_catalog_reader_for_tests(
                provider_catalog_repository,
            )),
    );
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let response = reqwest::Client::new()
        .get(format!(
            "{gateway_url}/api/admin/endpoints/providers/provider-codex/endpoints?skip=0&limit=50"
        ))
        .header(crate::api::constants::GATEWAY_HEADER, "rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
        .send()
        .await
        .expect("request should succeed");

    assert_eq!(response.status(), StatusCode::OK);
    let payload: serde_json::Value = response.json().await.expect("json body should parse");
    let items = payload.as_array().expect("payload should be an array");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["api_format"], "openai:responses");
    assert_eq!(items[0]["total_keys"], 1);
    assert_eq!(items[0]["active_keys"], 1);
    assert_eq!(items[1]["api_format"], "openai:image");
    assert_eq!(items[1]["total_keys"], 1);
    assert_eq!(items[1]["active_keys"], 1);
    assert_eq!(*upstream_hits.lock().expect("mutex should lock"), 0);

    gateway_handle.abort();
    upstream_handle.abort();
}

#[tokio::test]
async fn gateway_counts_inherited_windsurf_key_formats_for_admin_provider_endpoints() {
    let upstream_hits = Arc::new(Mutex::new(0usize));
    let upstream_hits_clone = Arc::clone(&upstream_hits);
    let upstream = Router::new().route(
        "/api/admin/endpoints/providers/provider-windsurf/endpoints",
        any(move |_request: Request| {
            let upstream_hits_inner = Arc::clone(&upstream_hits_clone);
            async move {
                *upstream_hits_inner.lock().expect("mutex should lock") += 1;
                (StatusCode::OK, Body::from("unexpected upstream hit"))
            }
        }),
    );

    let mut key = sample_key(
        "key-windsurf-a",
        "provider-windsurf",
        "openai:chat",
        "oauth-secret",
    );
    key.auth_type = "oauth".to_string();
    key.api_formats = None;

    let mut provider = sample_provider("provider-windsurf", "windsurf", 10);
    provider.provider_type = "windsurf".to_string();
    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider],
        vec![sample_endpoint(
            "endpoint-windsurf-chat",
            "provider-windsurf",
            "openai:chat",
            "https://server.codeium.com",
        )],
        vec![key],
    ));

    let (_, upstream_handle) = start_server(upstream).await;
    let gateway = build_router_with_state(
        AppState::new()
            .expect("gateway should build")
            .with_data_state_for_tests(GatewayDataState::with_provider_catalog_reader_for_tests(
                provider_catalog_repository,
            )),
    );
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let response = reqwest::Client::new()
        .get(format!(
            "{gateway_url}/api/admin/endpoints/providers/provider-windsurf/endpoints?skip=0&limit=50"
        ))
        .header(crate::api::constants::GATEWAY_HEADER, "rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
        .send()
        .await
        .expect("request should succeed");

    assert_eq!(response.status(), StatusCode::OK);
    let payload: serde_json::Value = response.json().await.expect("json body should parse");
    let items = payload.as_array().expect("payload should be an array");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], "endpoint-windsurf-chat");
    assert_eq!(items[0]["total_keys"], 1);
    assert_eq!(items[0]["active_keys"], 1);
    assert_eq!(*upstream_hits.lock().expect("mutex should lock"), 0);

    gateway_handle.abort();
    upstream_handle.abort();
}

#[tokio::test]
async fn gateway_returns_service_unavailable_for_admin_provider_endpoint_create_when_catalog_writer_unavailable(
) {
    let upstream_hits = Arc::new(Mutex::new(0usize));
    let upstream_hits_clone = Arc::clone(&upstream_hits);
    let upstream = Router::new().route(
        "/api/admin/endpoints/providers/provider-openai/endpoints",
        any(move |_request: Request| {
            let upstream_hits_inner = Arc::clone(&upstream_hits_clone);
            async move {
                *upstream_hits_inner.lock().expect("mutex should lock") += 1;
                (StatusCode::OK, Body::from("unexpected upstream hit"))
            }
        }),
    );

    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_provider("provider-openai", "openai", 10)],
        vec![],
        vec![],
    ));

    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let gateway = build_router_with_state(
        AppState::new()
            .expect("gateway should build")
            .with_data_state_for_tests(GatewayDataState::with_provider_catalog_reader_for_tests(
                provider_catalog_repository,
            )),
    );
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let response = reqwest::Client::new()
        .post(format!(
            "{gateway_url}/api/admin/endpoints/providers/provider-openai/endpoints"
        ))
        .header(crate::api::constants::GATEWAY_HEADER, "rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
        .json(&json!({
            "provider_id": "provider-openai",
            "api_format": "openai:chat",
            "base_url": "https://api.openai.example/"
        }))
        .send()
        .await
        .expect("request should succeed");

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let payload: serde_json::Value = response.json().await.expect("json body should parse");
    assert_eq!(payload["detail"], ADMIN_ENDPOINTS_DATA_UNAVAILABLE_DETAIL);
    assert_eq!(*upstream_hits.lock().expect("mutex should lock"), 0);

    gateway_handle.abort();
    upstream_handle.abort();
}

#[tokio::test]
async fn gateway_creates_admin_http_provider_endpoint_locally_with_trusted_admin_principal() {
    let upstream_hits = Arc::new(Mutex::new(0usize));
    let upstream_hits_clone = Arc::clone(&upstream_hits);
    let upstream = Router::new().route(
        "/api/admin/endpoints/providers/provider-openai/endpoints",
        any(move |_request: Request| {
            let upstream_hits_inner = Arc::clone(&upstream_hits_clone);
            async move {
                *upstream_hits_inner.lock().expect("mutex should lock") += 1;
                (StatusCode::OK, Body::from("unexpected upstream hit"))
            }
        }),
    );

    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_provider("provider-openai", "openai", 10)],
        vec![],
        vec![],
    ));

    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let gateway = build_router_with_state(
        AppState::new()
            .expect("gateway should build")
            .with_data_state_for_tests(
                GatewayDataState::with_provider_catalog_repository_for_tests(
                    provider_catalog_repository.clone(),
                ),
            ),
    );
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let response = reqwest::Client::new()
        .post(format!(
            "{gateway_url}/api/admin/endpoints/providers/provider-openai/endpoints"
        ))
        .header(crate::api::constants::GATEWAY_HEADER, "rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
        .json(&json!({
            "provider_id": "provider-openai",
            "api_format": "openai:chat",
            "base_url": "http://api.openai.example:8080/",
            "custom_path": "/v1/chat/completions",
            "max_retries": 5,
            "config": {"foo": "bar"},
            "proxy": {"url": "http://proxy.internal", "password": "secret"}
        }))
        .send()
        .await
        .expect("request should succeed");

    assert_eq!(response.status(), StatusCode::OK);
    let payload: serde_json::Value = response.json().await.expect("json body should parse");
    assert_eq!(payload["provider_id"], "provider-openai");
    assert_eq!(payload["provider_name"], "openai");
    assert_eq!(payload["api_format"], "openai:chat");
    assert_eq!(payload["base_url"], "http://api.openai.example:8080");
    assert_eq!(payload["custom_path"], "/v1/chat/completions");
    assert_eq!(payload["max_retries"], 5);
    assert_eq!(payload["total_keys"], 0);
    assert_eq!(payload["active_keys"], 0);
    assert_eq!(payload["proxy"]["url"], "http://proxy.internal/");
    assert_eq!(payload["proxy"]["password"], "***");
    assert_eq!(*upstream_hits.lock().expect("mutex should lock"), 0);

    let endpoints = provider_catalog_repository
        .list_endpoints_by_provider_ids(&["provider-openai".to_string()])
        .await
        .expect("endpoints should read");
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0].provider_id, "provider-openai");
    assert_eq!(endpoints[0].api_format, "openai:chat");
    assert_eq!(endpoints[0].base_url, "http://api.openai.example:8080");
    assert!(endpoints[0].is_active, "omitted is_active defaults to true");
    assert_eq!(endpoints[0].max_retries, Some(5));

    gateway_handle.abort();
    upstream_handle.abort();
}

#[tokio::test]
async fn gateway_rejects_streaming_policy_for_search_endpoint_before_catalog_write() {
    let mut create_provider = sample_provider("provider-search-create", "search-create", 10);
    create_provider.provider_type = "custom".to_string();
    let mut update_provider = sample_provider("provider-search-update", "search-update", 20);
    update_provider.provider_type = "custom".to_string();
    let mut existing_endpoint = sample_endpoint(
        "endpoint-search-update",
        "provider-search-update",
        "openai:search",
        "https://search.example/v1",
    );
    existing_endpoint.config = Some(json!({"marker": "kept"}));
    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![create_provider, update_provider],
        vec![existing_endpoint],
        vec![],
    ));

    let gateway = build_router_with_state(
        AppState::new()
            .expect("gateway should build")
            .with_data_state_for_tests(
                GatewayDataState::with_provider_catalog_repository_for_tests(
                    provider_catalog_repository.clone(),
                ),
            ),
    );
    let (gateway_url, gateway_handle) = start_server(gateway).await;
    let client = reqwest::Client::new();

    let create_response = client
        .post(format!(
            "{gateway_url}/api/admin/endpoints/providers/provider-search-create/endpoints"
        ))
        .header(GATEWAY_HEADER, "rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
        .json(&json!({
            "provider_id": "provider-search-create",
            "api_format": "openai:search",
            "base_url": "https://search.example/v1",
            "config": {"upstream_stream_policy": "force_stream"}
        }))
        .send()
        .await
        .expect("request should succeed");
    assert_eq!(create_response.status(), StatusCode::BAD_REQUEST);
    let create_payload: serde_json::Value = create_response
        .json()
        .await
        .expect("json body should parse");
    assert_eq!(
        create_payload["detail"],
        "OpenAI Search 端点仅支持非流式上游请求"
    );

    let update_response = client
        .put(format!(
            "{gateway_url}/api/admin/endpoints/endpoint-search-update"
        ))
        .header(GATEWAY_HEADER, "rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
        .json(&json!({
            "config": {"upstreamStreamPolicy": true}
        }))
        .send()
        .await
        .expect("request should succeed");
    assert_eq!(update_response.status(), StatusCode::BAD_REQUEST);
    let update_payload: serde_json::Value = update_response
        .json()
        .await
        .expect("json body should parse");
    assert_eq!(
        update_payload["detail"],
        "OpenAI Search 端点仅支持非流式上游请求"
    );

    let created = provider_catalog_repository
        .list_endpoints_by_provider_ids(&["provider-search-create".to_string()])
        .await
        .expect("endpoints should read");
    assert!(created.is_empty());
    let unchanged = provider_catalog_repository
        .list_endpoints_by_ids(&["endpoint-search-update".to_string()])
        .await
        .expect("endpoint should read");
    assert_eq!(unchanged.len(), 1);
    assert_eq!(unchanged[0].config, Some(json!({"marker": "kept"})));

    gateway_handle.abort();
}

#[tokio::test]
async fn gateway_updates_admin_http_provider_endpoint_locally_with_trusted_admin_principal() {
    let upstream_hits = Arc::new(Mutex::new(0usize));
    let upstream_hits_clone = Arc::clone(&upstream_hits);
    let upstream = Router::new().route(
        "/api/admin/endpoints/endpoint-openai-chat",
        any(move |_request: Request| {
            let upstream_hits_inner = Arc::clone(&upstream_hits_clone);
            async move {
                *upstream_hits_inner.lock().expect("mutex should lock") += 1;
                (StatusCode::OK, Body::from("unexpected upstream hit"))
            }
        }),
    );

    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_provider("provider-openai", "openai", 10)],
        vec![sample_endpoint(
            "endpoint-openai-chat",
            "provider-openai",
            "openai:chat",
            "https://api.openai.example",
        )
        .with_transport_fields(
            "https://api.openai.example".to_string(),
            None,
            None,
            Some(2),
            Some("/v1/chat/completions".to_string()),
            Some(json!({"foo":"old"})),
            None,
            Some(json!({"url":"http://proxy.internal","password":"secret"})),
        )
        .expect("endpoint transport should build")],
        vec![sample_key(
            "key-openai-a",
            "provider-openai",
            "openai:chat",
            "sk-test-a",
        )],
    ));

    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let gateway = build_router_with_state(
        AppState::new()
            .expect("gateway should build")
            .with_data_state_for_tests(
                GatewayDataState::with_provider_catalog_repository_for_tests(
                    provider_catalog_repository.clone(),
                ),
            ),
    );
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let response = reqwest::Client::new()
        .put(format!(
            "{gateway_url}/api/admin/endpoints/endpoint-openai-chat"
        ))
        .header(crate::api::constants::GATEWAY_HEADER, "rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
        .json(&json!({
            "base_url": "http://updated.openai.example:8080/",
            "custom_path": "/v1/responses",
            "max_retries": 5,
            "is_active": false,
            "config": {"foo": "new"},
            "proxy": {"url": "http://proxy-2.internal"}
        }))
        .send()
        .await
        .expect("request should succeed");

    assert_eq!(response.status(), StatusCode::OK);
    let payload: serde_json::Value = response.json().await.expect("json body should parse");
    assert_eq!(payload["id"], "endpoint-openai-chat");
    assert_eq!(payload["provider_id"], "provider-openai");
    assert_eq!(payload["api_format"], "openai:chat");
    assert_eq!(payload["base_url"], "http://updated.openai.example:8080");
    assert_eq!(payload["custom_path"], "/v1/responses");
    assert_eq!(payload["max_retries"], 5);
    assert_eq!(payload["is_active"], false);
    assert_eq!(payload["total_keys"], 1);
    assert_eq!(payload["active_keys"], 1);
    assert_eq!(payload["proxy"]["url"], "http://proxy-2.internal/");
    assert_eq!(payload["proxy"]["password"], serde_json::Value::Null);
    assert_eq!(*upstream_hits.lock().expect("mutex should lock"), 0);

    let endpoints = provider_catalog_repository
        .list_endpoints_by_ids(&["endpoint-openai-chat".to_string()])
        .await
        .expect("endpoints should read");
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0].base_url, "http://updated.openai.example:8080");
    assert_eq!(endpoints[0].custom_path.as_deref(), Some("/v1/responses"));
    assert_eq!(endpoints[0].max_retries, Some(5));
    assert!(!endpoints[0].is_active);
    assert_eq!(endpoints[0].config, Some(json!({"foo":"new"})));
    assert_eq!(
        endpoints[0].proxy,
        Some(json!({"url":"http://proxy-2.internal/"}))
    );

    gateway_handle.abort();
    upstream_handle.abort();
}

#[tokio::test]
async fn gateway_updates_fixed_provider_endpoint_base_url_as_template_override() {
    let mut provider = sample_provider("provider-codex", "codex", 10);
    provider.provider_type = "codex".to_string();
    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider],
        vec![sample_endpoint(
            "endpoint-codex-responses",
            "provider-codex",
            "openai:responses",
            "https://chatgpt.com/backend-api/codex",
        )],
        vec![],
    ));

    let gateway = build_router_with_state(
        AppState::new()
            .expect("gateway should build")
            .with_data_state_for_tests(
                GatewayDataState::with_provider_catalog_repository_for_tests(
                    provider_catalog_repository.clone(),
                ),
            ),
    );
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let response = reqwest::Client::new()
        .put(format!(
            "{gateway_url}/api/admin/endpoints/endpoint-codex-responses"
        ))
        .header(crate::api::constants::GATEWAY_HEADER, "rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
        .json(&json!({
            "base_url": "http://127.0.0.1:18181/v1",
            "max_retries": 0
        }))
        .send()
        .await
        .expect("request should succeed");

    let status = response.status();
    let payload: serde_json::Value = response.json().await.expect("json body should parse");
    assert_eq!(status, StatusCode::OK, "payload={payload}");
    assert_eq!(payload["base_url"], "http://127.0.0.1:18181/v1");

    let endpoints = provider_catalog_repository
        .list_endpoints_by_ids(&["endpoint-codex-responses".to_string()])
        .await
        .expect("endpoints should read");
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0].base_url, "http://127.0.0.1:18181/v1");
    assert_eq!(endpoints[0].max_retries, Some(0));
    assert!(endpoints[0]
        .config
        .as_ref()
        .and_then(|value| value.get("_aether_fixed_provider_template"))
        .and_then(|value| value.get("overrides"))
        .and_then(serde_json::Value::as_array)
        .is_some_and(|items| items.iter().any(|item| item.as_str() == Some("base_url"))));

    gateway_handle.abort();
}

#[tokio::test]
async fn gateway_deletes_admin_provider_endpoint_locally_with_trusted_admin_principal() {
    let upstream_hits = Arc::new(Mutex::new(0usize));
    let upstream_hits_clone = Arc::clone(&upstream_hits);
    let upstream = Router::new().route(
        "/api/admin/endpoints/endpoint-openai-chat",
        any(move |_request: Request| {
            let upstream_hits_inner = Arc::clone(&upstream_hits_clone);
            async move {
                *upstream_hits_inner.lock().expect("mutex should lock") += 1;
                (StatusCode::OK, Body::from("unexpected upstream hit"))
            }
        }),
    );

    let mut key_a = sample_key(
        "key-openai-a",
        "provider-openai",
        "openai:chat",
        "sk-test-a",
    );
    key_a.api_formats = Some(json!(["openai:chat", "openai:embedding"]));

    let mut key_b = sample_key(
        "key-openai-b",
        "provider-openai",
        "openai:chat",
        "sk-test-b",
    );
    key_b.api_formats = Some(json!(["openai:chat"]));

    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_provider("provider-openai", "openai", 10)],
        vec![sample_endpoint(
            "endpoint-openai-chat",
            "provider-openai",
            "openai:chat",
            "https://api.openai.example",
        )],
        vec![key_a, key_b],
    ));

    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let gateway = build_router_with_state(
        AppState::new()
            .expect("gateway should build")
            .with_data_state_for_tests(
                GatewayDataState::with_provider_catalog_repository_for_tests(
                    provider_catalog_repository.clone(),
                ),
            ),
    );
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let response = reqwest::Client::new()
        .delete(format!(
            "{gateway_url}/api/admin/endpoints/endpoint-openai-chat"
        ))
        .header(crate::api::constants::GATEWAY_HEADER, "rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
        .send()
        .await
        .expect("request should succeed");

    assert_eq!(response.status(), StatusCode::OK);
    let payload: serde_json::Value = response.json().await.expect("json body should parse");
    assert_eq!(payload["message"], "Endpoint endpoint-openai-chat 已删除");
    assert_eq!(payload["affected_keys_count"], 2);
    assert_eq!(*upstream_hits.lock().expect("mutex should lock"), 0);

    let endpoints = provider_catalog_repository
        .list_endpoints_by_ids(&["endpoint-openai-chat".to_string()])
        .await
        .expect("endpoints should read");
    assert!(endpoints.is_empty());

    let keys = provider_catalog_repository
        .list_keys_by_provider_ids(&["provider-openai".to_string()])
        .await
        .expect("keys should read");
    let key_a = keys
        .iter()
        .find(|key| key.id == "key-openai-a")
        .expect("key a should exist");
    let key_b = keys
        .iter()
        .find(|key| key.id == "key-openai-b")
        .expect("key b should exist");
    assert_eq!(key_a.api_formats, Some(json!(["openai:embedding"])));
    assert_eq!(key_b.api_formats, Some(json!([])));

    gateway_handle.abort();
    upstream_handle.abort();
}

#[tokio::test]
async fn gateway_handles_admin_get_endpoint_locally_with_trusted_admin_principal() {
    let upstream_hits = Arc::new(Mutex::new(0usize));
    let upstream_hits_clone = Arc::clone(&upstream_hits);
    let upstream = Router::new().route(
        "/api/admin/endpoints/endpoint-openai-chat",
        any(move |_request: Request| {
            let upstream_hits_inner = Arc::clone(&upstream_hits_clone);
            async move {
                *upstream_hits_inner.lock().expect("mutex should lock") += 1;
                (StatusCode::OK, Body::from("unexpected upstream hit"))
            }
        }),
    );

    let provider_catalog_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_provider("provider-openai", "openai", 10)],
        vec![sample_endpoint(
            "endpoint-openai-chat",
            "provider-openai",
            "openai:chat",
            "https://api.openai.example",
        )
        .with_timestamps(Some(1_711_000_000), Some(1_711_000_100))],
        vec![sample_key(
            "key-openai-a",
            "provider-openai",
            "openai:chat",
            "sk-test-a",
        )],
    ));

    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let gateway = build_router_with_state(
        AppState::new()
            .expect("gateway should build")
            .with_data_state_for_tests(GatewayDataState::with_provider_catalog_reader_for_tests(
                provider_catalog_repository,
            )),
    );
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let response = reqwest::Client::new()
        .get(format!(
            "{gateway_url}/api/admin/endpoints/endpoint-openai-chat"
        ))
        .header(crate::api::constants::GATEWAY_HEADER, "rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
        .send()
        .await
        .expect("request should succeed");

    assert_eq!(response.status(), StatusCode::OK);
    let payload: serde_json::Value = response.json().await.expect("json body should parse");
    assert_eq!(payload["id"], "endpoint-openai-chat");
    assert_eq!(payload["provider_id"], "provider-openai");
    assert_eq!(payload["provider_name"], "openai");
    assert_eq!(payload["api_format"], "openai:chat");
    assert_eq!(payload["total_keys"], 1);
    assert_eq!(payload["active_keys"], 1);
    assert_eq!(*upstream_hits.lock().expect("mutex should lock"), 0);

    gateway_handle.abort();
    upstream_handle.abort();
}

#[tokio::test]
async fn gateway_handles_admin_default_body_rules_locally_with_trusted_admin_principal() {
    let upstream_hits = Arc::new(Mutex::new(0usize));
    let upstream_hits_clone = Arc::clone(&upstream_hits);
    let upstream = Router::new().route(
        "/api/admin/endpoints/defaults/openai:responses/body-rules",
        any(move |_request: Request| {
            let upstream_hits_inner = Arc::clone(&upstream_hits_clone);
            async move {
                *upstream_hits_inner.lock().expect("mutex should lock") += 1;
                (StatusCode::OK, Body::from("unexpected upstream hit"))
            }
        }),
    );

    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let gateway = build_router_with_state(AppState::new().expect("gateway should build"));
    let (gateway_url, gateway_handle) = start_server(gateway).await;

    let response = reqwest::Client::new()
        .get(format!(
            "{gateway_url}/api/admin/endpoints/defaults/openai:responses/body-rules?provider_type=codex"
        ))
        .header(crate::api::constants::GATEWAY_HEADER, "rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
        .send()
        .await
        .expect("request should succeed");

    assert_eq!(response.status(), StatusCode::OK);
    let payload: serde_json::Value = response.json().await.expect("json body should parse");
    assert_eq!(payload["api_format"], "openai:responses");
    let rules = payload["body_rules"]
        .as_array()
        .expect("body_rules should be an array");
    assert!(rules.is_empty());
    assert_eq!(*upstream_hits.lock().expect("mutex should lock"), 0);

    gateway_handle.abort();
    upstream_handle.abort();
}

#[test]
fn provider_plugin_rejects_unavailable_native_format_after_binding() {
    crate::tests::run_async_test_on_large_stack(
        "provider_plugin_endpoint_validation",
        32 * 1024 * 1024,
        || async {
            let hits = Arc::new(Mutex::new(0usize));
            let trace = hits.clone();
            let plugin=Router::new().route("/v1/plugins",any(move ||{
        let trace=trace.clone();
        async move {
            *trace.lock().unwrap()+=1;
            axum::Json(json!({"plugins":[{"id":"sample","active_version":"1.0.0","versions":[{"version":"1.0.0","kind":"provider","provider_type":"custom","formats":["openai:responses"]}]}]}))
        }
    }));
            let (plugin_url, plugin_handle) = start_server(plugin).await;
            let _host = crate::providers::plugins::test_host(
                &url::Url::parse(&plugin_url).unwrap(),
                "test-plugin",
            )
            .await;
            let mut provider = sample_provider("provider-openai", "openai", 10);
            provider.config = Some(json!({"provider_plugin_id":"sample"}));
            let catalog = Arc::new(InMemoryProviderCatalogReadRepository::seed(
                vec![provider],
                vec![],
                vec![],
            ));
            let state = AppState::new().unwrap().with_data_state_for_tests(
                GatewayDataState::with_provider_catalog_repository_for_tests(catalog.clone()),
            );
            let (url, gateway) = start_server(build_router_with_state(state)).await;
            let res=reqwest::Client::new().post(format!("{url}/api/admin/endpoints/providers/provider-openai/endpoints"))
        .header(GATEWAY_HEADER,"rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER,"admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER,"admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER,"session-123")
        .json(&json!({"provider_id":"provider-openai","api_format":"claude:messages","base_url":"https://api.example.test"}))
        .send().await.unwrap();
            let endpoints = catalog
                .list_endpoints_by_provider_ids(&["provider-openai".to_string()])
                .await
                .unwrap();
            assert!(
                matches!(res.status().as_u16(), 400 | 409),
                "{}",
                res.status()
            );
            assert!(*hits.lock().unwrap() > 0);
            assert!(endpoints.is_empty());
            gateway.abort();
            plugin_handle.abort();
        },
    );
}
