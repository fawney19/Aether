use super::*;

#[test]
fn builds_pool_catalog_context_from_status_snapshot_and_auth_config() {
    let mut key = StoredProviderCatalogKey::new(
        "key-1".to_string(),
        "provider-1".to_string(),
        "key-1".to_string(),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should build")
    .with_transport_fields(
        None,
        "secret".to_string(),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("transport fields should build");
    key.status_snapshot = Some(json!({
        "account": {"blocked": false},
        "quota": {
            "usage_ratio": 0.25,
            "reset_seconds": 3600,
            "exhausted": false,
            "plan_type": "team"
        }
    }));
    key.success_count = Some(4);
    key.total_response_time_ms = Some(200);
    key.last_used_at_unix_secs = Some(1_711_000_123);

    let app = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(GatewayDataState::with_provider_catalog_reader_for_tests(
            Arc::new(InMemoryProviderCatalogReadRepository::seed(
                Vec::new(),
                Vec::new(),
                vec![key.clone()],
            )),
        ));

    let context = build_pool_catalog_key_context(
        PlannerAppState::new(&app),
        &ProviderPoolService::with_builtin_adapters(),
        &key,
        "codex",
        None,
    );

    assert_eq!(context.plan_tier.as_deref(), Some("team"));
    assert_eq!(context.quota_usage_ratio, Some(0.25));
    assert_eq!(context.quota_reset_seconds, Some(3600.0));
    assert_eq!(context.latency_avg_ms, Some(50.0));
    assert_eq!(context.catalog_lru_score, Some(1_711_000_123.0));
}

#[test]
fn pool_catalog_context_ignores_stale_codex_exhausted_snapshot_when_windows_have_capacity() {
    let mut key = sample_catalog_oauth_key("key-stale-exhausted");
    key.upstream_metadata = Some(json!({
        "codex": {
            "primary_used_percent": 100.0
        }
    }));
    key.status_snapshot = Some(json!({
        "quota": {
            "version": 2,
            "provider_type": "codex",
            "code": "exhausted",
            "exhausted": true,
            "usage_ratio": 0.0,
            "windows": [
                {
                    "code": "weekly",
                    "used_ratio": 0.0,
                    "remaining_ratio": 1.0
                },
                {
                    "code": "5h",
                    "used_ratio": 0.0,
                    "remaining_ratio": 1.0
                }
            ]
        }
    }));

    let app = app_state_with_catalog_key(key.clone());
    let context = build_pool_catalog_key_context(
        PlannerAppState::new(&app),
        &ProviderPoolService::with_builtin_adapters(),
        &key,
        "codex",
        None,
    );

    assert!(!context.quota_exhausted);
}

#[test]
fn pool_catalog_context_marks_codex_metadata_exhausted() {
    let mut key = sample_catalog_oauth_key("key-metadata-exhausted");
    key.upstream_metadata = Some(json!({
        "codex": {
            "secondary_used_percent": 100.0
        }
    }));

    let app = app_state_with_catalog_key(key.clone());
    let context = build_pool_catalog_key_context(
        PlannerAppState::new(&app),
        &ProviderPoolService::with_builtin_adapters(),
        &key,
        "codex",
        None,
    );

    assert!(context.quota_exhausted);
}

#[test]
fn pool_catalog_context_preserves_snapshot_exhaustion_for_snapshot_only_providers() {
    let mut key = sample_catalog_oauth_key("key-antigravity-exhausted");
    key.status_snapshot = Some(json!({
        "quota": {
            "version": 2,
            "provider_type": "antigravity",
            "code": "exhausted",
            "exhausted": true,
            "windows": [
                {
                    "code": "gemini-2.5-pro",
                    "used_ratio": 1.0,
                    "remaining_ratio": 0.0
                }
            ]
        }
    }));

    let app = app_state_with_catalog_key(key.clone());
    let context = build_pool_catalog_key_context(
        PlannerAppState::new(&app),
        &ProviderPoolService::with_builtin_adapters(),
        &key,
        "antigravity",
        None,
    );

    assert!(context.quota_exhausted);
}

#[test]
fn pool_catalog_context_scopes_antigravity_exhaustion_to_requested_model() {
    let mut key = sample_catalog_oauth_key("key-antigravity-model-quota");
    key.status_snapshot = Some(json!({
        "quota": {
            "version": 2,
            "provider_type": "antigravity",
            "exhausted": false,
            "windows": [
                {
                    "code": "model:gemini-3.1-pro-high",
                    "scope": "model",
                    "model": "gemini-3.1-pro-high",
                    "used_ratio": 1.0,
                    "is_exhausted": true
                },
                {
                    "code": "model:gemini-3-flash-agent",
                    "scope": "model",
                    "model": "gemini-3-flash-agent",
                    "used_ratio": 0.1,
                    "is_exhausted": false
                }
            ]
        }
    }));

    let app = app_state_with_catalog_key(key.clone());
    let exhausted = build_pool_catalog_key_context(
        PlannerAppState::new(&app),
        &ProviderPoolService::with_builtin_adapters(),
        &key,
        "antigravity",
        Some("gemini-3.1-pro-high"),
    );
    let available = build_pool_catalog_key_context(
        PlannerAppState::new(&app),
        &ProviderPoolService::with_builtin_adapters(),
        &key,
        "antigravity",
        Some("gemini-3-flash-agent"),
    );

    assert!(exhausted.quota_exhausted);
    assert!(!available.quota_exhausted);
}

#[test]
fn pool_catalog_context_marks_known_banned_account_from_metadata() {
    let mut key = sample_catalog_oauth_key("key-account-banned");
    key.upstream_metadata = Some(json!({
        "codex": {
            "account_disabled": true,
            "reason": "deactivated_workspace"
        }
    }));

    let app = app_state_with_catalog_key(key.clone());
    let context = build_pool_catalog_key_context(
        PlannerAppState::new(&app),
        &ProviderPoolService::with_builtin_adapters(),
        &key,
        "codex",
        None,
    );

    assert!(context.account_blocked);
}

fn sample_catalog_oauth_key(key_id: &str) -> StoredProviderCatalogKey {
    StoredProviderCatalogKey::new(
        key_id.to_string(),
        "provider-1".to_string(),
        key_id.to_string(),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should build")
    .with_transport_fields(
        None,
        "secret".to_string(),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("transport fields should build")
}

fn app_state_with_catalog_key(key: StoredProviderCatalogKey) -> AppState {
    AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(GatewayDataState::with_provider_catalog_reader_for_tests(
            Arc::new(InMemoryProviderCatalogReadRepository::seed(
                Vec::new(),
                Vec::new(),
                vec![key],
            )),
        ))
}
