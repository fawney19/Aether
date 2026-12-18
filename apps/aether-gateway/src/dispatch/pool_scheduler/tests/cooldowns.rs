use super::*;

#[tokio::test]
async fn pool_key_cursor_allows_parallel_requests_to_use_same_healthy_key() {
    let app = AppState::new().expect("state should build");
    let provider_config = Some(json!({ "pool_advanced": { "lru_enabled": true } }));
    let group = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "pool-group",
        10,
        provider_config.clone(),
    );
    let mut cursor = PoolKeyCursor::new(PlannerAppState::new(&app), group, None, None, None);
    cursor.queued_candidates = VecDeque::from([
        sample_eligible_candidate(
            "provider-pool",
            "endpoint-1",
            "key-a",
            10,
            provider_config.clone(),
        ),
        sample_eligible_candidate(
            "provider-pool",
            "endpoint-1",
            "key-b",
            10,
            provider_config.clone(),
        ),
    ]);

    let candidate = cursor
        .next_key()
        .await
        .expect("cursor should return the first healthy key");
    assert_eq!(candidate.candidate.key_id, "key-a");
    assert_eq!(candidate.orchestration.pool_key_index, Some(0));
    assert!(candidate.orchestration.pool_key_lease.is_none());
    assert!(!cursor
        .skip_reason_counts
        .contains_key("pool_key_lease_busy"));

    let group = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "pool-group",
        10,
        provider_config,
    );
    let mut second_cursor = PoolKeyCursor::new(PlannerAppState::new(&app), group, None, None, None);
    second_cursor.queued_candidates = VecDeque::from([
        sample_eligible_candidate(
            "provider-pool",
            "endpoint-1",
            "key-a",
            10,
            Some(json!({ "pool_advanced": { "lru_enabled": true } })),
        ),
        sample_eligible_candidate(
            "provider-pool",
            "endpoint-1",
            "key-b",
            10,
            Some(json!({ "pool_advanced": { "lru_enabled": true } })),
        ),
    ]);
    let second_candidate = second_cursor
        .next_key()
        .await
        .expect("second request should also be allowed to pick the same healthy key");
    assert_eq!(second_candidate.candidate.key_id, "key-a");
    assert!(second_candidate.orchestration.pool_key_lease.is_none());
}

#[tokio::test]
async fn pool_key_cursor_skips_key_after_account_cooldown_is_recorded() {
    let app = AppState::new().expect("state should build");
    let provider_config = Some(json!({ "pool_advanced": { "lru_enabled": true } }));
    let group = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "pool-group",
        10,
        provider_config.clone(),
    );
    let pool_config = pool_config_for_candidate(&group).expect("pool config should parse");
    let mut cursor = PoolKeyCursor::new(PlannerAppState::new(&app), group, None, None, None);
    cursor.queued_candidates = VecDeque::from([
        sample_eligible_candidate(
            "provider-pool",
            "endpoint-1",
            "key-a",
            10,
            provider_config.clone(),
        ),
        sample_eligible_candidate("provider-pool", "endpoint-1", "key-b", 10, provider_config),
    ]);

    record_provider_pool_error(
        app.runtime_state.as_ref(),
        "provider-pool",
        "key-a",
        &pool_config,
        429,
        None,
        None,
    )
    .await;

    let candidate = cursor
        .next_key()
        .await
        .expect("cursor should skip cooled-down key and return next key");
    assert_eq!(candidate.candidate.key_id, "key-b");
    assert_eq!(candidate.orchestration.pool_key_index, Some(0));
    assert!(candidate.orchestration.pool_key_lease.is_none());
    assert_eq!(cursor.skip_reason_counts.get("pool_cooldown"), Some(&1));
}

#[tokio::test]
async fn pool_key_cursor_continues_after_exhausted_window() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "skip_exhausted_accounts": true
        }
    }));
    let (provider, endpoint, mut keys, rows) = large_pool_fixture(3, provider_config.clone());
    for key in keys.iter_mut().take(2) {
        key.status_snapshot = Some(json!({
            "quota": {
                "provider_type": "openai",
                "exhausted": true,
                "usage_ratio": 1.0,
                "windows": [
                    {
                        "code": "daily",
                        "used_ratio": 1.0,
                        "remaining_ratio": 0.0
                    }
                ]
            }
        }));
    }

    let data_state =
        GatewayDataState::with_provider_catalog_and_minimal_candidate_selection_for_tests(
            Arc::new(InMemoryProviderCatalogReadRepository::seed(
                vec![provider],
                vec![endpoint],
                keys,
            )),
            Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(rows)),
        )
        .with_encryption_key_for_tests(aether_crypto::DEVELOPMENT_ENCRYPTION_KEY);
    let app = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(data_state);
    let group = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "pool-group",
        10,
        provider_config,
    );

    let mut cursor = PoolKeyCursor::new(PlannerAppState::new(&app), group, None, None, None);
    cursor.scan = aether_scheduling_dispatch::PoolScanBudget::new(
        aether_scheduling_dispatch::PoolWindowConfig {
            window_size: 2,
            page_size: 2,
            max_scan: 4,
        },
        cursor.scan.absolute_max_scanned_keys().into(),
    );

    let candidate = cursor
        .next_key()
        .await
        .expect("cursor should scan past an exhausted window");
    assert_eq!(candidate.candidate.key_id, "key-00002");
    assert_eq!(candidate.orchestration.pool_key_index, Some(0));
    assert!(candidate.orchestration.pool_key_lease.is_none());
    assert_eq!(
        cursor
            .skip_reason_counts
            .get(aether_scheduling_pool::POOL_ACCOUNT_EXHAUSTED_SKIP_REASON),
        Some(&2)
    );

    let skipped = cursor.take_skipped_candidates();
    assert_eq!(skipped.len(), 2);
    assert!(skipped.iter().all(|candidate| {
        candidate.skip_reason == aether_scheduling_pool::POOL_ACCOUNT_EXHAUSTED_SKIP_REASON
    }));
}

#[tokio::test]
async fn pool_key_cursor_reserve_minimum_quota_filters_pages_and_sticky_hits() {
    for reserve_enabled in [false, true] {
        for sticky in [false, true] {
            for used_percent in [99.0, 98.0, 83.0] {
                let provider_config = Some(json!({
                    "pool_advanced": {
                        "reserve_minimum_quota": reserve_enabled,
                        "skip_exhausted_accounts": false
                    }
                }));
                let provider =
                    sample_codex_pool_provider("provider-pool", 0, provider_config.clone());
                let endpoint = sample_codex_pool_endpoint("provider-pool", "endpoint-1");
                let mut reserved = sample_codex_pool_key("provider-pool", "key-low");
                reserved.status_snapshot = Some(json!({
                    "quota": {
                        "provider_type": "codex",
                        "updated_at": 100,
                        "allowed": false,
                        "exhausted": true,
                        "code": "exhausted",
                        "windows": [{
                            "code": "weekly",
                            "scope": "account",
                            "used_ratio": 1.0,
                            "reset_at": 4_102_444_800u64
                        }]
                    }
                }));
                reserved.upstream_metadata = Some(json!({
                    "codex": {
                        "updated_at": 200,
                        "primary_used_percent": used_percent,
                        "primary_reset_at": 4_102_444_800u64
                    }
                }));
                let ready = sample_codex_pool_key("provider-pool", "key-ready");
                let rows = vec![
                    sample_codex_pool_row("provider-pool", "endpoint-1", "key-low", 0),
                    sample_codex_pool_row("provider-pool", "endpoint-1", "key-ready", 0),
                ];
                let data_state = GatewayDataState::with_provider_catalog_and_minimal_candidate_selection_for_tests(
                    Arc::new(InMemoryProviderCatalogReadRepository::seed(
                        vec![provider], vec![endpoint], vec![reserved, ready],
                    )),
                    Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(rows)),
                )
                .with_encryption_key_for_tests(aether_crypto::DEVELOPMENT_ENCRYPTION_KEY);
                let app = AppState::new()
                    .expect("state should build")
                    .with_data_state_for_tests(data_state);
                let group =
                    sample_codex_pool_group("provider-pool", "endpoint-1", 0, provider_config);
                let pool_config =
                    pool_config_for_candidate(&group).expect("pool config should parse");
                let sticky_token = sticky.then_some("reserve-session");
                if sticky {
                    record_provider_pool_success(
                        app.runtime_state.as_ref(),
                        "provider-pool",
                        "key-low",
                        &pool_config,
                        sticky_token,
                        0,
                        None,
                    )
                    .await;
                }
                let mut cursor =
                    PoolKeyCursor::new(PlannerAppState::new(&app), group, sticky_token, None, None);
                cursor.scan = aether_scheduling_dispatch::PoolScanBudget::new(
                    aether_scheduling_dispatch::PoolWindowConfig {
                        window_size: 1,
                        page_size: 1,
                        ..cursor.scan.window()
                    },
                    cursor.scan.absolute_max_scanned_keys().into(),
                );
                let mut returned = Vec::new();
                while let Some(candidate) = cursor.next_key().await {
                    returned.push(candidate.candidate.key_id);
                }
                let reserve_reached = reserve_enabled && used_percent >= 99.0;
                assert_eq!(
                    returned.contains(&"key-low".to_string()),
                    !reserve_reached,
                    "reserve={reserve_enabled}, sticky={sticky}, used={used_percent}"
                );
                assert!(returned.contains(&"key-ready".to_string()));
                if reserve_reached {
                    assert_eq!(
                        cursor
                            .skip_reason_counts
                            .get(POOL_ACCOUNT_EXHAUSTED_SKIP_REASON),
                        Some(&1)
                    );
                } else if sticky {
                    assert_eq!(returned.first().map(String::as_str), Some("key-low"));
                }
            }
        }
    }
}
