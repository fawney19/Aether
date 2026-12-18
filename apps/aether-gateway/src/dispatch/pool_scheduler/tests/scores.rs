use super::*;

#[tokio::test]
async fn pool_key_cursor_does_not_spend_scan_budget_on_missing_score_rows() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "score_top_n": 128
        }
    }));
    let (provider, endpoint, keys, rows) = large_pool_fixture(1, provider_config.clone());
    let scores = (0..128)
        .map(|index| {
            sample_provider_key_pool_score(
                "provider-pool",
                &format!("missing-key-{index:03}"),
                1_000.0 - index as f64,
            )
        })
        .collect::<Vec<_>>();

    let data_state =
        GatewayDataState::with_provider_catalog_and_minimal_candidate_selection_for_tests(
            Arc::new(InMemoryProviderCatalogReadRepository::seed(
                vec![provider],
                vec![endpoint],
                keys,
            )),
            Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(rows)),
        )
        .with_pool_score_repository_for_tests(Arc::new(InMemoryPoolMemberScoreRepository::seed(
            scores,
        )))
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
    let candidate = cursor
        .next_key()
        .await
        .expect("cursor should fall back to catalog rows after stale scores");

    assert_eq!(candidate.candidate.key_id, "key-00000");
    assert_eq!(cursor.scan.scanned_keys(), 1);
    assert_eq!(cursor.scan.budget_scanned_keys(), 1);
    assert_eq!(
        cursor.skip_reason_counts.get("pool_score_member_missing"),
        Some(&128)
    );
}

#[tokio::test]
async fn inactive_pool_key_with_stale_score_does_not_exhaust_pool() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "score_top_n": 128,
            "scheduling_presets": [
                {"preset": "single_account", "enabled": true},
                {"preset": "priority_first", "enabled": true}
            ]
        }
    }));
    let (provider, endpoint, mut keys, mut rows) = large_pool_fixture(2, provider_config.clone());
    keys[1].is_active = false;
    rows.retain(|row| row.key_id != "key-00001");
    let scores = vec![
        sample_provider_key_pool_score("provider-pool", "key-00000", 5.0),
        sample_provider_key_pool_score("provider-pool", "key-00001", 20.0),
    ];
    let data_state =
        GatewayDataState::with_provider_catalog_and_minimal_candidate_selection_for_tests(
            Arc::new(InMemoryProviderCatalogReadRepository::seed(
                vec![provider],
                vec![endpoint],
                keys,
            )),
            Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(rows)),
        )
        .with_pool_score_repository_for_tests(Arc::new(InMemoryPoolMemberScoreRepository::seed(
            scores,
        )))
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

    let candidate = cursor
        .next_key()
        .await
        .expect("active key must stay schedulable beside a stale inactive score");

    assert_eq!(candidate.candidate.key_id, "key-00000");
    assert_eq!(
        cursor.skip_reason_counts.get("pool_score_member_missing"),
        Some(&1)
    );
}

#[tokio::test]
async fn stale_inactive_score_only_does_not_exhaust_pool() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "score_top_n": 128,
            "scheduling_presets": [
                {"preset": "single_account", "enabled": true},
                {"preset": "priority_first", "enabled": true}
            ]
        }
    }));
    let (provider, endpoint, mut keys, mut rows) = large_pool_fixture(2, provider_config.clone());
    keys[1].is_active = false;
    rows.retain(|row| row.key_id != "key-00001");
    let scores = vec![sample_provider_key_pool_score(
        "provider-pool",
        "key-00001",
        20.0,
    )];
    let data_state =
        GatewayDataState::with_provider_catalog_and_minimal_candidate_selection_for_tests(
            Arc::new(InMemoryProviderCatalogReadRepository::seed(
                vec![provider],
                vec![endpoint],
                keys,
            )),
            Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(rows)),
        )
        .with_pool_score_repository_for_tests(Arc::new(InMemoryPoolMemberScoreRepository::seed(
            scores,
        )))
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

    let candidate = cursor
        .next_key()
        .await
        .expect("catalog rows must remain schedulable when the only score is stale");

    assert_eq!(candidate.candidate.key_id, "key-00000");
}

#[tokio::test]
async fn score_candidates_continue_across_pool_windows() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "score_top_n": 128,
            "score_fallback_scan_limit": 128
        }
    }));
    let (provider, endpoint, keys, rows) = large_pool_fixture(128, provider_config.clone());
    let scores = (0..128)
        .map(|index| {
            sample_provider_key_pool_score(
                "provider-pool",
                &format!("key-{index:05}"),
                1_000.0 - index as f64,
            )
        })
        .collect::<Vec<_>>();
    let data_state =
        GatewayDataState::with_provider_catalog_and_minimal_candidate_selection_for_tests(
            Arc::new(InMemoryProviderCatalogReadRepository::seed(
                vec![provider],
                vec![endpoint],
                keys,
            )),
            Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(rows)),
        )
        .with_pool_score_repository_for_tests(Arc::new(InMemoryPoolMemberScoreRepository::seed(
            scores,
        )))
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

    let mut returned_key_ids = Vec::new();
    while let Some(candidate) = cursor.next_key().await {
        returned_key_ids.push(candidate.candidate.key_id);
    }

    assert_eq!(returned_key_ids.len(), 32);
    assert!(returned_key_ids.iter().any(|key_id| key_id == "key-00112"));
    assert!(returned_key_ids.iter().any(|key_id| key_id == "key-00127"));
    assert_eq!(cursor.score_next_offset, 128);
    assert!(cursor.score_phase_exhausted);
    assert_eq!(cursor.score_schedule_interest_count, 16);
    assert_eq!(cursor.scan.scanned_keys(), 128);
    assert_eq!(cursor.scan.budget_scanned_keys(), 128);
}

#[tokio::test]
async fn score_and_fallback_duplicate_does_not_consume_scan_budget_twice() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "score_top_n": 1,
            "score_fallback_scan_limit": 2
        }
    }));
    let (provider, endpoint, keys, rows) = large_pool_fixture(2, provider_config.clone());
    let data_state =
        GatewayDataState::with_provider_catalog_and_minimal_candidate_selection_for_tests(
            Arc::new(InMemoryProviderCatalogReadRepository::seed(
                vec![provider],
                vec![endpoint],
                keys,
            )),
            Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(rows)),
        )
        .with_pool_score_repository_for_tests(Arc::new(InMemoryPoolMemberScoreRepository::seed(
            vec![sample_provider_key_pool_score(
                "provider-pool",
                "key-00000",
                1_000.0,
            )],
        )))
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

    let mut returned_key_ids = vec![
        cursor
            .next_key()
            .await
            .expect("one candidate should schedule")
            .candidate
            .key_id,
        cursor
            .next_key()
            .await
            .expect("the other candidate should schedule")
            .candidate
            .key_id,
    ];
    returned_key_ids.sort();

    assert_eq!(returned_key_ids, ["key-00000", "key-00001"]);
    assert_eq!(cursor.scan.scanned_keys(), 3);
    assert_eq!(cursor.scan.budget_scanned_keys(), 2);
}
