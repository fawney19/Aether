use super::*;

#[tokio::test]
async fn pool_key_cursor_does_not_spend_effective_scan_budget_on_exhausted_accounts() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "skip_exhausted_accounts": true
        }
    }));
    let (provider, endpoint, mut keys, rows) = large_pool_fixture(700, provider_config.clone());
    for key in keys.iter_mut().take(600) {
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
    assert_eq!(
        cursor.scan.window().max_scan,
        aether_scheduling_dispatch::DEFAULT_POOL_MAX_SCAN
    );
    assert!(
        cursor.scan.absolute_max_scanned_keys() > cursor.scan.window().max_scan,
        "pool config scan limit should be retained as the absolute cap"
    );

    let candidate = cursor
        .next_key()
        .await
        .expect("cursor should scan past exhausted accounts within the absolute cap");
    let key_index = candidate
        .candidate
        .key_id
        .strip_prefix("key-")
        .and_then(|value| value.parse::<usize>().ok())
        .expect("fixture key id should contain a numeric suffix");
    assert!(
        key_index >= 600,
        "cursor should not return one of the exhausted leading keys"
    );
    assert_eq!(candidate.orchestration.pool_key_index, Some(0));
    assert_eq!(cursor.scan.scanned_keys(), 640);
    assert_eq!(cursor.scan.budget_scanned_keys(), 40);
    assert_eq!(
        cursor
            .skip_reason_counts
            .get(aether_scheduling_pool::POOL_ACCOUNT_EXHAUSTED_SKIP_REASON),
        Some(&600)
    );
}

#[tokio::test]
async fn pool_key_cursor_does_not_spend_effective_scan_budget_on_blocked_accounts() {
    const BLOCKED_COUNT: usize = 1_600;
    let provider_config = Some(json!({ "pool_advanced": {} }));
    let (provider, endpoint, mut keys, rows) =
        large_pool_fixture(BLOCKED_COUNT + 100, provider_config.clone());
    for key in keys.iter_mut().take(BLOCKED_COUNT) {
        key.oauth_invalid_reason = Some("blocked account".to_string());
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
    assert_eq!(
        cursor.scan.window().max_scan,
        aether_scheduling_dispatch::DEFAULT_POOL_MAX_SCAN
    );
    assert!(
        cursor.scan.absolute_max_scanned_keys() >= u32::try_from(BLOCKED_COUNT + 1).unwrap(),
        "default absolute scan cap should allow scanning past a large blocked prefix"
    );

    let candidate = cursor
        .next_key()
        .await
        .expect("cursor should scan past blocked accounts within the absolute cap");
    let key_index = candidate
        .candidate
        .key_id
        .strip_prefix("key-")
        .and_then(|value| value.parse::<usize>().ok())
        .expect("fixture key id should contain a numeric suffix");
    assert!(
        key_index >= BLOCKED_COUNT,
        "cursor should not return one of the blocked leading keys"
    );
    assert_eq!(candidate.orchestration.pool_key_index, Some(0));
    assert!(
        cursor.scan.budget_scanned_keys() <= aether_scheduling_dispatch::DEFAULT_POOL_PAGE_SIZE,
        "blocked accounts should not consume effective scan budget"
    );
    assert_eq!(
        cursor
            .skip_reason_counts
            .get(aether_scheduling_pool::POOL_ACCOUNT_BLOCKED_SKIP_REASON),
        Some(&(BLOCKED_COUNT as u32))
    );
}
