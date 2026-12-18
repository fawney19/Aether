//! Exercise the same admin API used by the Vue plugin center. The opt-in
//! integration case runs against a disposable host started by the local verifier.
use super::*;
use crate::api::constants::{
    GATEWAY_HEADER, TRUSTED_ADMIN_SESSION_ID_HEADER, TRUSTED_ADMIN_USER_ID_HEADER,
    TRUSTED_ADMIN_USER_ROLE_HEADER,
};
use aether_data_contracts::repository::provider_catalog::ProviderCatalogReadRepository;
use serde_json::Value;

const NATIVE: &str = "gemini:generate_content";
const PLUGIN: &str = "gemini";
const PLUGINS: &str = "/api/admin/provider-plugins";

fn admin(request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    request
        .header(GATEWAY_HEADER, "rust-phase3b")
        .header(TRUSTED_ADMIN_USER_ID_HEADER, "admin-user-123")
        .header(TRUSTED_ADMIN_USER_ROLE_HEADER, "admin")
        .header(TRUSTED_ADMIN_SESSION_ID_HEADER, "session-123")
}

async fn send(request: reqwest::RequestBuilder, status: u16) -> Value {
    let response = admin(request).send().await.unwrap();
    let code = response.status().as_u16();
    let body = response.text().await.unwrap();
    assert_eq!(code, status, "{body}");
    if body.is_empty() {
        return Value::Null;
    }
    serde_json::from_str(&body).unwrap_or_else(|_| panic!("expected JSON, got {body}"))
}

async fn bind_and_check(
    url: &str,
    catalog: &InMemoryProviderCatalogReadRepository,
    client: &reqwest::Client,
) -> (String, String) {
    let input = json!({"name":"gemini-test","provider_type":"custom","config":{"provider_plugin_id":PLUGIN}});
    let mut bad = input.clone();
    bad["proxy"] = json!({"enabled":true,"node_id":"test"});
    send(
        client
            .post(format!("{url}/api/admin/providers/"))
            .json(&bad),
        400,
    )
    .await;
    assert!(catalog.list_providers(false).await.unwrap().is_empty());
    let created = send(
        client
            .post(format!("{url}/api/admin/providers/"))
            .json(&input),
        200,
    )
    .await;
    let id = created["id"].as_str().unwrap().to_owned();
    let endpoints = catalog
        .list_endpoints_by_provider_ids(std::slice::from_ref(&id))
        .await
        .unwrap();
    assert_eq!(endpoints.len(), 1);
    let endpoint = &endpoints[0];
    assert!(endpoint.is_active);
    assert_eq!(endpoint.api_format, NATIVE);
    assert_eq!(endpoint.base_url, "https://provider-plugin.invalid");
    let capabilities = send(
        client.get(format!("{url}{PLUGINS}/{PLUGIN}/capabilities")),
        200,
    )
    .await;
    assert_eq!(capabilities["formats"], json!([NATIVE]));
    assert!(capabilities["active_version"].is_string());
    let impact = send(client.get(format!("{url}{PLUGINS}/{PLUGIN}/impact")), 200).await;
    assert_eq!(impact["providers"][0]["id"], id);
    send(client.delete(format!("{url}{PLUGINS}/{PLUGIN}")), 409).await;
    send(
        client
            .post(format!(
                "{url}/api/admin/endpoints/providers/{id}/endpoints"
            ))
            .json(&json!({"provider_id":id,"api_format":"openai:chat"})),
        409,
    )
    .await;
    send(
        client
            .put(format!("{url}/api/admin/endpoints/{}", endpoint.id))
            .json(&json!({"proxy":{"enabled":true,"node_id":"test"}})),
        400,
    )
    .await;
    (id, endpoint.id.clone())
}

async fn detach_and_check(
    url: &str,
    catalog: &InMemoryProviderCatalogReadRepository,
    client: &reqwest::Client,
    id: &str,
    endpoint: &str,
) {
    send(
        client
            .patch(format!("{url}/api/admin/providers/{id}"))
            .json(&json!({"config":{"provider_plugin_id":null}})),
        200,
    )
    .await;
    let endpoints = catalog
        .list_endpoints_by_provider_ids(&[id.to_owned()])
        .await
        .unwrap();
    assert_eq!(endpoints.len(), 1);
    assert!(!endpoints[0].is_active);
    send(
        client
            .put(format!("{url}/api/admin/endpoints/{endpoint}"))
            .json(&json!({"is_active":true})),
        400,
    )
    .await;
    send(
        client
            .put(format!("{url}/api/admin/endpoints/{endpoint}"))
            .json(&json!({"is_active":true,"base_url":"https://example.test"})),
        200,
    )
    .await;
}

#[test]
fn provider_plugin_creates_compatible_endpoints_and_disables_managed_urls_on_detach() {
    crate::tests::run_async_test_on_large_stack(
        "provider-plugin-create",
        32 * 1024 * 1024,
        || async {
            let mock = Router::new().route(
                "/v1/plugins/gemini/capabilities",
                any(|| async {
                    Json(json!({"plugins":[{"id": PLUGIN, "active_version": "1","versions": [{
                        "version": "1", "kind": "provider", "provider_type": "custom",
                        "formats": [NATIVE], "auth": {"profile": "api_key"}, "capabilities": {"stream": true}
                    }]}]}))
                }),
            );
            let (host, worker) = start_server(mock).await;
            let _host =
                crate::providers::plugins::test_host(&url::Url::parse(&host).unwrap(), "test")
                    .await;
            let catalog = Arc::new(InMemoryProviderCatalogReadRepository::default());
            let state = crate::AppState::new().unwrap().with_data_state_for_tests(
                GatewayDataState::with_provider_catalog_repository_for_tests(catalog.clone()),
            );
            let (url, gateway) = start_server(build_router_with_state(state)).await;
            let client = reqwest::Client::new();
            let (id, endpoint) = bind_and_check(&url, &catalog, &client).await;
            detach_and_check(&url, &catalog, &client, &id, &endpoint).await;
            gateway.abort();
            worker.abort();
        },
    );
}

// Populate the scheduler with a public model mapped to the provider, endpoint
// and account just created through the real admin API. No handcrafted plan or
// mock transport is used by the client request.
async fn public_client_gateway(
    catalog: Arc<InMemoryProviderCatalogReadRepository>,
    provider_id: &str,
    endpoint_id: &str,
) -> crate::AppState {
    let keys = catalog
        .list_keys_by_provider_ids(&[provider_id.to_owned()])
        .await
        .unwrap();
    assert_eq!(keys.len(), 1);
    let mut account = sample_local_openai_auth_snapshot("plugin-client-id", "plugin-user-id");
    account.user_allowed_providers = None;
    account.api_key_allowed_providers = None;
    account.user_allowed_api_formats = Some(vec!["claude:messages".into()]);
    account.api_key_allowed_api_formats = account.user_allowed_api_formats.clone();
    let candidate = StoredMinimalCandidateSelectionRow {
        provider_id: provider_id.into(),
        provider_name: "gemini-test".into(),
        endpoint_id: endpoint_id.into(),
        endpoint_api_format: NATIVE.into(),
        endpoint_api_family: Some("gemini".into()),
        key_id: keys[0].id.clone(),
        key_name: keys[0].name.clone(),
        key_api_formats: Some(vec![NATIVE.into()]),
        key_global_priority_by_format: Some(json!({(NATIVE): 1})),
        model_provider_model_name: "model-a".into(),
        model_provider_model_mappings: Some(vec![StoredProviderModelMapping {
            name: "model-a".into(),
            priority: 1,
            api_formats: Some(vec![NATIVE.into()]),
            endpoint_ids: None,
            operations: None,
        }]),
        ..sample_local_openai_candidate_row()
    };
    let auth = InMemoryAuthApiKeySnapshotRepository::seed(vec![(
        Some(hash_api_key("plugin-test-client")),
        account,
    )]);
    let candidates = InMemoryMinimalCandidateSelectionReadRepository::seed(vec![candidate]);
    let data = GatewayDataState::with_auth_candidate_selection_provider_catalog_request_candidates_and_usage_for_tests(
        Arc::new(auth),
        Arc::new(candidates),
        catalog,
        Arc::new(InMemoryRequestCandidateRepository::default()),
        Arc::new(InMemoryUsageReadRepository::default()),
        DEVELOPMENT_ENCRYPTION_KEY,
    );
    crate::AppState::new()
        .unwrap()
        .with_data_state_for_tests(data)
}

#[test]
#[ignore = "uses an isolated test host and signed Gemini releases via tools/verify_provider_plugins.py"]
fn provider_plugin_native_lifecycle() {
    crate::tests::run_async_test_on_large_stack(
        "provider-plugin-e2e",
        32 * 1024 * 1024,
        || async {
            let address = std::env::var("AE_DISPOSABLE_PLUGIN_HOST")
                .expect("use tools/verify_provider_plugins.py");
            let host = url::Url::parse(&address).unwrap();
            assert_eq!(host.host_str(), Some("127.0.0.1"));
            let _host = crate::providers::plugins::test_host(&host, "ae-integration-fixture").await;
            let catalog = Arc::new(InMemoryProviderCatalogReadRepository::default());
            let data = GatewayDataState::with_auth_candidate_selection_provider_catalog_request_candidates_and_usage_for_tests(
                Arc::new(InMemoryAuthApiKeySnapshotRepository::seed(vec![])),
                Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(vec![])),
                catalog.clone(),
                Arc::new(InMemoryRequestCandidateRepository::default()),
                Arc::new(InMemoryUsageReadRepository::default()),
                DEVELOPMENT_ENCRYPTION_KEY,
            );
            let state = crate::AppState::new()
                .unwrap()
                .with_data_state_for_tests(data);
            let (url, gateway) = start_server(build_router_with_state(state)).await;
            let client = reqwest::Client::new();
            let base = format!("{url}{PLUGINS}");
            for version in ["1.0.0", "1.1.0", "2.0.0"] {
                send(
                    client
                        .post(format!("{base}/install"))
                        .json(&json!({"id":PLUGIN,"version":version})),
                    204,
                )
                .await;
            }
            let activate = |version: &str| {
                client
                    .post(format!("{base}/{PLUGIN}/activate"))
                    .json(&json!({"version":version}))
            };
            send(activate("1.0.0"), 204).await;
            let list = send(client.get(format!("{base}?summary=true&limit=2")), 200).await;
            assert_eq!(list["total"], 3);
            assert_eq!(list["plugins"][0]["versions"].as_array().unwrap().len(), 2);
            let detail = send(client.get(format!("{base}/{PLUGIN}/versions/1.0.0")), 200).await;
            assert_eq!(detail["metadata_verified"], true);
            let (id, endpoint) = bind_and_check(&url, &catalog, &client).await;
            send(activate("2.0.0"), 409).await;
            let create_key = |auto_fetch: bool| {
                client
                    .post(format!("{url}/api/admin/endpoints/providers/{id}/keys"))
                    .json(&json!({
                        "name": "gemini-key", "api_formats": [NATIVE], "api_key": "test-key",
                        "auth_type": "api_key", "auto_fetch_models": auto_fetch
                    }))
            };
            send(create_key(true), 400).await;
            send(create_key(false), 200).await;
            let result = send(
                client
                    .post(format!("{url}/api/admin/provider-query/test-model"))
                    .json(&json!({"provider_id":id,"model":"model-a","api_format":NATIVE})),
                200,
            )
            .await;
            assert_eq!(result["success"], true, "{result}");
            // The custom provider profile defaults to same-format only. Enable
            // conversion through the same switch used by the provider drawer.
            send(
                client
                    .patch(format!("{url}/api/admin/providers/{id}"))
                    .json(&json!({"enable_format_conversion": true})),
                200,
            )
            .await;
            let stored = catalog.list_providers(false).await.unwrap();
            assert!(stored[0].enable_format_conversion);
            assert_eq!(
                stored[0].config.as_ref().unwrap()["provider_plugin_id"],
                PLUGIN
            );
            let state = public_client_gateway(catalog.clone(), &id, &endpoint).await;
            let (public_url, public_gateway) = start_server(build_router_with_state(state)).await;
            let messages = |stream: bool| {
                client
                    .post(format!("{public_url}/v1/messages"))
                    .header("x-api-key", "plugin-test-client")
                    .header("anthropic-version", "2023-06-01")
                    .json(&json!({
                        "model": "gpt-5", "max_tokens": 64, "stream": stream,
                        "messages": [{"role": "user", "content": "client question"}]
                    }))
                    .timeout(std::time::Duration::from_secs(30))
            };
            let mut response = messages(true).send().await.unwrap();
            if !response.status().is_success() {
                panic!(
                    "public SSE request failed: {} {}",
                    response.status(),
                    response.text().await.unwrap()
                );
            }
            assert!(response.headers().get("x-aether-plugin-version").is_none());
            let mut output = Vec::new();
            while !String::from_utf8_lossy(&output).contains("first") {
                let Some(chunk) = response.chunk().await.unwrap() else {
                    panic!(
                        "missing initial SSE text: {}",
                        String::from_utf8_lossy(&output)
                    );
                };
                output.extend_from_slice(&chunk);
            }
            send(activate("1.1.0"), 204).await;
            let list = send(client.get(&base), 200).await;
            assert_eq!(list["plugins"][0]["active_version"], "1.1.0");
            while let Some(chunk) = response.chunk().await.unwrap() {
                output.extend_from_slice(&chunk);
            }
            let output = String::from_utf8(output).unwrap();
            assert!(
                output.contains("plugin reply") && output.contains("message_stop"),
                "{output}"
            );
            let after = messages(false).send().await.unwrap();
            let result: Value = after.json().await.unwrap();
            assert_eq!(result["type"], "message", "{result}");
            assert!(
                result["content"].to_string().contains("plugin reply"),
                "{result}"
            );
            public_gateway.abort();
            send(activate("1.0.0"), 204).await;
            detach_and_check(&url, &catalog, &client, &id, &endpoint).await;
            send(client.delete(format!("{base}/{PLUGIN}")), 204).await;
            let list = send(client.get(&base), 200).await;
            assert_eq!(list["plugins"], json!([]));
            gateway.abort();
        },
    );
}
