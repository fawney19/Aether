use super::binding::validate_release;
use super::*;
use crate::providers::plugins::host::Registry;
use aether_data_contracts::repository::provider_catalog::StoredProviderCatalogProvider;
use axum::http::Method;

#[test]
fn plugin_install_only_forwards_a_recognized_source() {
    let staged = json!({"id":"example","version":"1.0.0"});
    let decoded: Install = serde_json::from_value(staged.clone()).unwrap();
    assert_eq!(json!(decoded), staged);
    let registry = json!({"id":"example","version":"1.0.0","source":"registry"});
    let decoded: Install = serde_json::from_value(registry.clone()).unwrap();
    assert_eq!(json!(decoded), registry);
    assert!(serde_json::from_value::<Install>(
        json!({"id":"example","version":"1.0.0","source":"https://unknown.example"})
    )
    .is_err());
}

#[tokio::test]
async fn provider_plugin_repository_routes_forward_host_contract() {
    use crate::api::control::{classify_control_route, GatewayPublicRequestContext};
    use crate::observability::audit::AdminAuditEvent;
    use axum::body::{to_bytes, Bytes};
    use axum::http::HeaderMap;
    use axum::routing::{get, post};
    use axum::Router;
    use serde_json::Value;

    const REPO: &str = "https://github.com/test-provider/test-plugin";
    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let url = url::Url::parse(&format!("http://{address}/")).unwrap();
    let _host = crate::providers::plugins::test_host(&url, "plugin-admin-test").await;
    let host = Router::new()
        .route(
            "/v1/repositories",
            get(|| async { Json(json!({"repositories": [{"url": REPO, "id": "sample"}]})) }).post(
                |headers: HeaderMap, Json(body): Json<Value>| async move {
                    assert_eq!(headers["x-aether-plugin-token"], "plugin-admin-test");
                    if body == json!({"url": REPO}) {
                        (StatusCode::CREATED, Json(json!({"url": REPO}))).into_response()
                    } else {
                        (
                            StatusCode::UNPROCESSABLE_ENTITY,
                            "Invalid GitHub repository URL",
                        )
                            .into_response()
                    }
                },
            ),
        )
        .route(
            "/v1/plugins/install",
            post(|Json(body): Json<Value>| async move {
                let expected_source = match body["id"].as_str() {
                    Some("sample") => "github",
                    Some("approved") => "official",
                    _ => panic!("unexpected plugin"),
                };
                assert_eq!(body["version"], "1.2.3");
                assert_eq!(body["source"], expected_source);
                StatusCode::NO_CONTENT
            }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, host).await.unwrap() });
    let app = crate::AppState::new().unwrap();
    let headers = HeaderMap::new();
    for (method, suffix, body, status, expected) in [
        (
            Method::GET,
            "repositories",
            None,
            StatusCode::OK,
            Some(json!({"repositories": [{"url": REPO, "id": "sample"}]})),
        ),
        (
            Method::POST,
            "repositories",
            Some(json!({"url":REPO})),
            StatusCode::CREATED,
            Some(json!({"url":REPO})),
        ),
        (
            Method::POST,
            "repositories",
            Some(json!({"url":"invalid"})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some(json!({"detail":"Invalid GitHub repository URL"})),
        ),
        (
            Method::POST,
            "install",
            Some(json!({"id":"sample","version":"1.2.3","source":"github"})),
            StatusCode::NO_CONTENT,
            None,
        ),
        (
            Method::POST,
            "install",
            Some(json!({"id":"approved","version":"1.2.3","source":"official"})),
            StatusCode::NO_CONTENT,
            None,
        ),
    ] {
        let uri = format!("/api/admin/provider-plugins/{suffix}")
            .parse()
            .unwrap();
        let context = GatewayPublicRequestContext::from_request_parts(
            "test",
            &method,
            &uri,
            &headers,
            classify_control_route(&method, &uri, &headers),
        );
        let bytes = body.map(|v| Bytes::from(v.to_string()));
        let request = AdminRouteRequest::new(&app, &context, &address, &headers, bytes.as_ref());
        let response = handle(request).await;
        assert_eq!(response.status(), status);
        if status == StatusCode::CREATED {
            let event = response.extensions().get::<AdminAuditEvent>().unwrap();
            assert_eq!(event.action, "register_plugin_repository");
            assert_eq!(event.target_id, REPO);
        }
        if let Some(expected) = expected {
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), expected);
        }
    }
    server.abort();
}

#[test]
fn plugin_binding_requires_an_active_compatible_release() {
    let registry: Registry = serde_json::from_value(json!({"plugins": [
        {"id":"chat","active_version":"1","versions":[{"version":"1","formats":["openai:chat"]}]},
        {"id":"codex","active_version":"2","versions":[{"version":"2","formats":["openai:responses"]}]},
        {"id":"generic","active_version":"1","versions":[{"version":"1","formats":["openai:responses"],"kind":"provider","provider_type":"custom","provider_type_inferred":true}]},
        {"id":"legacy-codex","active_version":"1","versions":[{"version":"1","formats":["openai:responses"],"kind":"provider","provider_type":"codex","provider_type_inferred":true}]},
        {"id":"declared-codex","active_version":"1","versions":[{"version":"1","formats":["openai:responses"],"kind":"provider","provider_type":"codex"}]},
        {"id":"declared-custom","active_version":"1","versions":[{"version":"1","formats":["openai:responses"],"kind":"provider","provider_type":"custom"}]},
        {"id":"bad-auth","active_version":"1","versions":[{"version":"1","formats":["openai:chat"],"kind":"provider","provider_type":"custom","auth":{"profile":"codex_oauth"}}]},
        {"id":"bad-feature","active_version":"1","versions":[{"version":"1","formats":["openai:chat"],"capabilities":{"stream":true,"websocket":true}}]},
        {"id":"empty","active_version":"1","versions":[{"version":"1","formats":[]}]},
        {"id":"wrong-kind","active_version":"1","versions":[{"version":"1","formats":["openai:responses"],"kind":"future-plugin","provider_type":"custom"}]},
        {"id":"incomplete","active_version":"1","versions":[{"version":"1","formats":["openai:responses"],"provider_type":"custom"}]},
        {"id":"staged","active_version":null,"versions":[{"version":"1","formats":["openai:responses"]}]}
    ]})).unwrap();
    for (kind, id, ok) in [
        ("custom", "chat", true),
        ("codex", "codex", true),
        ("custom", "codex", true),
        ("codex", "generic", true),
        ("custom", "legacy-codex", true),
        ("codex", "declared-codex", true),
        ("custom", "declared-codex", false),
        ("codex", "declared-custom", false),
        ("custom", "declared-custom", true),
        ("custom", "bad-auth", false),
        ("custom", "bad-feature", false),
        ("custom", "empty", false),
        ("custom", "wrong-kind", false),
        ("custom", "incomplete", false),
        ("vertex_ai", "chat", false),
        ("codex", "chat", false),
        ("custom", "staged", false),
        ("custom", "unknown", false),
    ] {
        assert_eq!(validate_release(&registry, kind, id).is_ok(), ok);
    }
}

#[tokio::test]
async fn activating_a_release_checks_bound_provider_types_and_enabled_native_formats() {
    use crate::api::control::{classify_control_route, GatewayPublicRequestContext};
    use crate::data::GatewayDataState;
    use aether_data_contracts::repository::provider_catalog::StoredProviderCatalogEndpoint;
    use aether_data_runtime::repository::provider_catalog::InMemoryProviderCatalogReadRepository;
    use axum::{
        body::Bytes,
        http::HeaderMap,
        routing::{get, post},
        Router,
    };
    use std::sync::Arc;

    let listener = crate::tests::support::bind_loopback_listener()
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let url = url::Url::parse(&format!("http://{address}/")).unwrap();
    let _host = crate::providers::plugins::test_host(&url, "test").await;
    let host = Router::new()
        .route("/v1/plugins", get(|| async {
            Json(json!({"plugins":[{"id":"sample","active_version":"1","versions":[
                {"version":"1","formats":["openai:responses"]},
                {"version":"2","kind":"provider","provider_type":"codex","formats":["openai:responses"]},
                {"version":"3","kind":"provider","provider_type":"custom","formats":["openai:chat"]},
                {"version":"4","kind":"provider","provider_type":"custom","formats":["openai:responses"]}
            ]}]}))
        }))
        .route("/v1/plugins/sample/activate", post(|Json(input): Json<Activate>| async move {
            assert!(matches!(input.version.as_str(), "1" | "4"));
            StatusCode::NO_CONTENT
        }));
    let server = tokio::spawn(async move { axum::serve(listener, host).await.unwrap() });
    let mut provider =
        StoredProviderCatalogProvider::new("p".into(), "Existing".into(), None, "custom".into())
            .unwrap();
    provider.config = Some(json!({"provider_plugin_id":"sample"}));
    let endpoints = [
        ("responses", "openai:responses", true),
        ("messages", "claude:messages", false),
    ]
    .into_iter()
    .map(|(id, format, active)| {
        StoredProviderCatalogEndpoint::new(
            id.into(),
            provider.id.clone(),
            format.into(),
            None,
            None,
            active,
        )
        .unwrap()
    })
    .collect();
    let data = GatewayDataState::with_provider_catalog_repository_for_tests(Arc::new(
        InMemoryProviderCatalogReadRepository::seed(vec![provider], endpoints, vec![]),
    ));
    let app = crate::AppState::new()
        .unwrap()
        .with_data_state_for_tests(data);
    let uri = "/api/admin/provider-plugins/sample/activate"
        .parse()
        .unwrap();
    let headers = HeaderMap::new();
    let context = GatewayPublicRequestContext::from_request_parts(
        "test",
        &Method::POST,
        &uri,
        &headers,
        classify_control_route(&Method::POST, &uri, &headers),
    );
    for (version, expected) in [
        ("1", StatusCode::NO_CONTENT),
        ("2", StatusCode::CONFLICT),
        ("3", StatusCode::CONFLICT),
        ("4", StatusCode::NO_CONTENT),
    ] {
        let input = Bytes::from(json!({"version":version}).to_string());
        let request = AdminRouteRequest::new(&app, &context, &address, &headers, Some(&input));
        assert_eq!(handle(request).await.status(), expected, "{version}");
    }
    server.abort();
}

#[tokio::test]
async fn whole_plugin_uninstall_rejects_a_binding_even_on_an_inactive_provider() {
    use crate::api::control::{classify_control_route, GatewayPublicRequestContext};
    use crate::data::GatewayDataState;
    use aether_data_runtime::repository::provider_catalog::InMemoryProviderCatalogReadRepository;

    use std::sync::Arc;

    let mut provider = StoredProviderCatalogProvider::new(
        "provider-x".into(),
        "Example".into(),
        None,
        "custom".into(),
    )
    .unwrap();
    provider.config = Some(json!({"provider_plugin_id": "weather"}));
    provider.is_active = false;
    let data = GatewayDataState::with_provider_catalog_repository_for_tests(Arc::new(
        InMemoryProviderCatalogReadRepository::seed(vec![provider], vec![], vec![]),
    ));
    let app = crate::AppState::new()
        .unwrap()
        .with_data_state_for_tests(data);
    let uri = "/api/admin/provider-plugins/weather".parse().unwrap();
    let headers = axum::http::HeaderMap::new();
    let context = GatewayPublicRequestContext::from_request_parts(
        "test",
        &Method::DELETE,
        &uri,
        &headers,
        classify_control_route(&Method::DELETE, &uri, &headers),
    );
    let address = "127.0.0.1:3000".parse().unwrap();
    let request = AdminRouteRequest::new(&app, &context, &address, &headers, None);
    assert_eq!(handle(request).await.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn provider_plugin_deletion_and_binding_use_exclusive_mutation_lease() {
    let app = crate::AppState::new().unwrap();
    let state = AdminAppState::new(&app);
    let nested = synchronized(&state, synchronized(&state, async {}))
        .await
        .unwrap();
    assert_eq!(nested.unwrap_err().status, StatusCode::CONFLICT);
    assert!(synchronized(&state, async {}).await.is_ok());
}

mod writes {
    use super::coordination::WriteTarget;
    use super::*;
    use crate::data::GatewayDataState;
    use aether_data_contracts::repository::provider_catalog::{
        ProviderCatalogReadRepository, ProviderCatalogWriteRepository,
        StoredProviderCatalogEndpoint as Endpoint, StoredProviderCatalogKey as Key,
    };
    use aether_data_runtime::repository::provider_catalog::InMemoryProviderCatalogReadRepository as Catalog;
    use std::sync::Arc;

    fn provider() -> StoredProviderCatalogProvider {
        StoredProviderCatalogProvider::new("p".into(), "Example".into(), None, "custom".into())
            .unwrap()
    }

    fn bind(original: &StoredProviderCatalogProvider) -> StoredProviderCatalogProvider {
        let mut bound = original.clone();
        bound.config = Some(json!({"provider_plugin_id": "sample"}));
        bound
    }

    fn endpoint() -> Endpoint {
        Endpoint::new(
            "chat".into(),
            "p".into(),
            "openai:chat".into(),
            None,
            None,
            true,
        )
        .unwrap()
    }

    fn key(id: &str) -> Key {
        Key::new(
            id.into(),
            "p".into(),
            id.into(),
            "api_key".into(),
            None,
            false,
        )
        .unwrap()
    }

    fn app_with_cache(repository: &Arc<Catalog>) -> crate::AppState {
        let data = GatewayDataState::with_provider_catalog_repository_for_tests(repository.clone())
            .with_cached_provider_catalog_reader_for_tests(repository.clone())
            .with_encryption_key_for_tests(aether_crypto::DEVELOPMENT_ENCRYPTION_KEY);
        crate::AppState::new()
            .unwrap()
            .with_data_state_for_tests(data)
    }

    #[tokio::test]
    async fn plugin_mutations_recheck_bindings_after_another_instance_commits() {
        let original = provider();
        let repo = Arc::new(Catalog::seed(vec![original.clone()], vec![], vec![]));
        let app = app_with_cache(&repo);
        let state = AdminAppState::new(&app);

        // Warm both caches. Writing through the repository simulates another
        // gateway instance, which cannot evict the local entries.
        let ids = std::slice::from_ref(&original.id);
        state.list_provider_catalog_providers(false).await.unwrap();
        state
            .read_provider_catalog_providers_by_ids(ids)
            .await
            .unwrap();
        let mut bound = original.clone();
        bound.is_active = false;
        bound.config = Some(json!({"provider_plugin_id": "sample"}));
        repo.update_provider(&bound).await.unwrap();
        assert!(binding_id(
            &state
                .read_provider_catalog_providers_by_ids(ids)
                .await
                .unwrap()[0]
        )
        .is_none());
        let bindings = bound_providers(&state, "sample").await.unwrap();
        assert_eq!(bindings.len(), 1);
        assert!(!bindings[0].is_active);

        let mut active = key("proxy");
        active.is_active = true;
        active.proxy = Some(json!({"enabled": true}));
        let err = guard_key_write(&state, &original, &[active], async {
            panic!("stale key write")
        })
        .await
        .unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        let err = guard_endpoint_write(&state, &original, &endpoint(), async {
            panic!("stale endpoint write")
        })
        .await
        .unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        let err = update_provider(&state, &original, &original)
            .await
            .unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(bound_providers(&state, "sample").await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn provider_replacement_preserves_a_concurrent_edit_to_the_same_unbound_provider() {
        let original = provider();
        let repo = Arc::new(Catalog::seed(vec![original.clone()], vec![], vec![]));
        let app = app_with_cache(&repo);
        let state = AdminAppState::new(&app);
        let ids = std::slice::from_ref(&original.id);
        state
            .read_provider_catalog_providers_by_ids(ids)
            .await
            .unwrap();
        let mut updated = original.clone();
        updated.proxy = Some(json!({"node_id":"proxy"}));
        repo.update_provider(&updated).await.unwrap();

        // Neither the old name edit nor the first binding may clear the newer proxy.
        let mut renamed = original.clone();
        renamed.name = "Old edit".to_owned();
        for replacement in [renamed, bind(&original)] {
            let err = update_provider(&state, &original, &replacement)
                .await
                .unwrap_err();
            assert_eq!(err.status, StatusCode::CONFLICT);
        }
        assert_eq!(
            repo.list_providers_by_ids(ids).await.unwrap()[0].proxy,
            updated.proxy
        );
        assert!(
            guard_endpoint_write(&state, &original, &endpoint(), async {})
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn stale_builtin_type_cannot_bypass_a_new_custom_binding() {
        let mut old = provider();
        old.provider_type = "gemini_cli".to_owned();
        let repo = Arc::new(Catalog::seed(vec![bind(&provider())], vec![], vec![]));
        let app = app_with_cache(&repo);
        let state = AdminAppState::new(&app);
        let mut active = key("models");
        active.is_active = true;
        active.auto_fetch_models = true;
        let err = guard_key_write(&state, &old, &[active], async {
            panic!("stale built-in key write")
        })
        .await
        .unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(
            update_provider(&state, &old, &old)
                .await
                .unwrap_err()
                .status,
            StatusCode::CONFLICT
        );
    }

    #[tokio::test]
    async fn first_binding_excludes_same_provider_edits_but_not_unrelated_changes() {
        let original = provider();
        let repo = Arc::new(Catalog::seed(vec![original.clone()], vec![], vec![]));
        let app = app_with_cache(&repo);
        let state = AdminAppState::new(&app);
        let result = synchronized(
            &state,
            guard_endpoint_write(&state, &original, &endpoint(), async { 42 }),
        )
        .await
        .unwrap();
        assert_eq!(result.unwrap(), 42);
        let err = coordination::with_current_provider(
            &state,
            &original,
            WriteTarget::ReplaceProvider(&bind(&original)),
            guard_endpoint_write(&state, &original, &endpoint(), async {
                panic!("racing first binding")
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert!(
            guard_endpoint_write(&state, &original, &endpoint(), async {})
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn plugin_leases_exclude_writes_from_a_second_redis_client() {
        use aether_runtime_state::{RedisClientConfig, RuntimeState};
        use aether_testing_support::ManagedRedisServer;

        let redis = match ManagedRedisServer::start().await {
            Ok(server) => server,
            Err(err) if err.to_string().contains("No such file or directory") => {
                eprintln!("skipping plugin lease test without redis-server: {err}");
                return;
            }
            Err(err) => panic!("redis server should start: {err}"),
        };
        let original = provider();
        let repo = Arc::new(Catalog::seed(vec![original.clone()], vec![], vec![]));
        let gateway = || async {
            let runtime = RuntimeState::redis(
                RedisClientConfig {
                    url: redis.redis_url().to_owned(),
                    key_prefix: Some("test-plugin-leases".to_owned()),
                },
                None,
            )
            .await
            .unwrap();
            app_with_cache(&repo).with_runtime_state(Arc::new(runtime))
        };
        let first = gateway().await;
        let second = gateway().await;
        let writer = AdminAppState::new(&first);
        let other = AdminAppState::new(&second);
        let endpoint = endpoint();

        // While the first binding is held, both the provider edit and a
        // host-wide activation must see the other client's leases.
        let next = bind(&original);
        let target = WriteTarget::ReplaceProvider(&next);
        coordination::with_current_provider(&writer, &original, target, async {
            let edit = guard_endpoint_write(&other, &original, &endpoint, async {
                panic!("provider edit must wait for binding")
            })
            .await;
            assert_eq!(edit.unwrap_err().status, StatusCode::CONFLICT);
            let activation = synchronized(&other, async {}).await;
            assert_eq!(activation.unwrap_err().status, StatusCode::CONFLICT);
            Ok(())
        })
        .await
        .unwrap();
        coordination::with_current_provider(&other, &original, target, async { Ok(()) })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn batch_enable_checks_all_keys_before_writing_and_allows_clearing_a_proxy() {
        let mut bound = provider();
        bound.config = Some(json!({"provider_plugin_id": "sample"}));
        let mut conflicting = key("b");
        conflicting.proxy = Some(json!({"node_id":"proxy"}));
        let repo = Arc::new(Catalog::seed(
            vec![bound.clone()],
            vec![],
            vec![key("a"), conflicting],
        ));
        let app = app_with_cache(&repo);
        let state = AdminAppState::new(&app);
        let action = |name: &str| {
            serde_json::from_value(json!({
                "action":name, "key_ids":["a","b"]
            }))
            .unwrap()
        };
        let response = state
            .build_admin_pool_batch_action_response(&bound.id, action("enable"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let ids = std::slice::from_ref(&bound.id);
        let keys = repo.list_keys_by_provider_ids(ids).await.unwrap();
        assert_eq!(keys.len(), 2);
        assert!(keys.iter().all(|key| !key.is_active));
        for name in ["clear_proxy", "enable"] {
            let response = state
                .build_admin_pool_batch_action_response(&bound.id, action(name))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
        }
        let keys = repo.list_keys_by_provider_ids(ids).await.unwrap();
        assert!(keys.iter().all(|key| key.is_active && key.proxy.is_none()));
    }

    #[tokio::test]
    async fn batch_import_reports_only_conflicting_rows_and_continues() {
        let mut bound = provider();
        bound.config = Some(json!({"provider_plugin_id": "sample"}));
        let repo = Arc::new(Catalog::seed(vec![bound.clone()], vec![endpoint()], vec![]));
        let app = app_with_cache(&repo);
        let state = AdminAppState::new(&app);
        let payload = serde_json::from_value(json!({"keys": [
            {"name":"a", "api_key":"first"},
            {"name":"b", "api_key":"second", "settings":{"proxy_node_id":"proxy"}},
            {"name":"c", "api_key":"third"}
        ]}))
        .unwrap();
        let response = state
            .build_admin_pool_batch_import_response(&bound.id, payload)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(payload["imported"], 2, "{payload}");
        assert_eq!(payload["errors"].as_array().unwrap().len(), 1);
        assert_eq!(payload["errors"][0]["index"], 1);
        assert!(payload["errors"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("出站代理"));
        let keys = repo.list_keys_by_provider_ids(&[bound.id]).await.unwrap();
        assert_eq!(keys.len(), 2);
        assert!(keys
            .iter()
            .all(|key| key.name != "b" && key.proxy.is_none()));
    }
}
