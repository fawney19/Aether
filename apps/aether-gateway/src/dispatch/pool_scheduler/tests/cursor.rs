use super::*;

#[test]
fn pool_key_cursor_records_runtime_miss_when_exhausted_without_returning_key() {
    let app = AppState::new().expect("state should build");
    let trace_id = "trace-pool-exhausted-runtime-miss";
    app.set_local_execution_runtime_miss_diagnostic(
        trace_id,
        LocalExecutionRuntimeMissDiagnostic {
            reason: "candidate_evaluation_incomplete".to_string(),
            requested_model: Some("gpt-5".to_string()),
            candidate_count: Some(1),
            ..LocalExecutionRuntimeMissDiagnostic::default()
        },
    );
    let group = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "pool-group",
        10,
        Some(json!({ "pool_advanced": { "lru_enabled": true } })),
    );
    let mut cursor = PoolKeyCursor::new(PlannerAppState::new(&app), group, None, None, None)
        .with_runtime_miss_diagnostic(trace_id, true);
    cursor.record_skip_reason("pool_cooldown");
    cursor.record_skip_reason("pool_cooldown");
    cursor.record_skip_reason("transport_snapshot_missing");

    cursor.log_exhausted();
    apply_local_runtime_candidate_terminal_reason(&app, trace_id, "no_local_sync_plans");

    let diagnostic = app
        .take_local_execution_runtime_miss_diagnostic(trace_id)
        .expect("runtime miss diagnostic should exist");
    assert_eq!(diagnostic.reason, "all_candidates_skipped");
    assert_eq!(diagnostic.skipped_candidate_count, Some(2));
    assert_eq!(diagnostic.skip_reasons.get("pool_cooldown"), Some(&1));
    assert_eq!(
        diagnostic.skip_reasons.get("transport_snapshot_missing"),
        Some(&1)
    );
}

#[tokio::test]
async fn pool_key_cursor_rechecks_cooldown_for_frozen_window_candidates() {
    let app = AppState::new().expect("state should build");
    let provider_config = Some(json!({
        "pool_advanced": {
            "rate_limit_cooldown_seconds": 300
        }
    }));
    let group = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "pool-group",
        10,
        provider_config.clone(),
    );
    let mut cursor =
        PoolKeyCursor::new(PlannerAppState::new(&app), group.clone(), None, None, None);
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
        sample_eligible_candidate("provider-pool", "endpoint-1", "key-c", 10, provider_config),
    ]);

    let first = cursor.next_key().await.expect("first key should schedule");
    assert_eq!(first.candidate.key_id, "key-a");

    let pool_config = pool_config_for_candidate(&group).expect("pool config should parse");
    record_provider_pool_error(
        app.runtime_state.as_ref(),
        "provider-pool",
        "key-b",
        &pool_config,
        429,
        None,
        None,
    )
    .await;

    let second = cursor
        .next_key()
        .await
        .expect("second key should skip the cooled-down frozen key");
    assert_eq!(second.candidate.key_id, "key-c");
    assert_eq!(second.orchestration.pool_key_index, Some(1));

    let skipped = cursor.take_skipped_candidates();
    assert_eq!(
        skipped
            .iter()
            .map(|item| (item.candidate.key_id.as_str(), item.skip_reason))
            .collect::<Vec<_>>(),
        vec![("key-b", "pool_cooldown")]
    );
}

#[tokio::test]
async fn pool_key_cursor_filters_expanded_keys_by_routing_profile_allowed_keys() {
    let app = AppState::new().expect("state should build");
    let provider_config = Some(json!({ "pool_advanced": { "lru_enabled": true } }));
    let group = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "pool-group",
        10,
        provider_config.clone(),
    );
    let routing_policy = routing_policy_with_allowed_keys(["key-b"]);
    let mut cursor = PoolKeyCursor::new_with_routing_policy(
        PlannerAppState::new(&app),
        group,
        None,
        None,
        None,
        Some(&routing_policy),
    );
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

    let candidate = cursor
        .next_key()
        .await
        .expect("cursor should skip disallowed pool key and return allowed key");
    assert_eq!(candidate.candidate.key_id, "key-b");
    assert_eq!(candidate.orchestration.pool_key_index, Some(0));
    assert_eq!(
        candidate.orchestration.candidate_group_id.as_deref(),
        Some(
            "provider=provider-pool|endpoint=endpoint-1|model=model-1|selected_model=gpt-5|api_format=openai:chat|singleton_key=*"
        )
    );
    assert_eq!(
        cursor
            .skip_reason_counts
            .get(ROUTING_PROFILE_DISALLOWED_KEY_SKIP_REASON),
        Some(&1)
    );
    let skipped = cursor.take_skipped_candidates();
    assert_eq!(
        skipped
            .iter()
            .map(|item| (item.candidate.key_id.as_str(), item.skip_reason))
            .collect::<Vec<_>>(),
        vec![("key-a", ROUTING_PROFILE_DISALLOWED_KEY_SKIP_REASON)]
    );
}

#[tokio::test]
async fn routing_allowed_key_outside_score_top_n_is_materialized_directly() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "score_top_n": 16,
            "score_fallback_scan_limit": 16
        }
    }));
    let (provider, endpoint, keys, rows) = large_pool_fixture(32, provider_config.clone());
    let scores = (0..16)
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
    let routing_policy = routing_policy_with_allowed_keys(["key-00031"]);
    let mut cursor = PoolKeyCursor::new_with_routing_policy(
        PlannerAppState::new(&app),
        group,
        None,
        None,
        None,
        Some(&routing_policy),
    );

    let candidate = cursor
        .next_key()
        .await
        .expect("the only routing-allowed key should not be lost to score preselection");

    assert_eq!(candidate.candidate.key_id, "key-00031");
    assert_eq!(cursor.scan.scanned_keys(), 1);
    assert_eq!(cursor.scan.budget_scanned_keys(), 1);
}

#[tokio::test]
async fn routing_allowed_keys_continue_across_pool_pages() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "scheduling_presets": [
                {"preset": "lru", "enabled": false}
            ],
            "score_top_n": 16,
            "score_fallback_scan_limit": 128
        }
    }));
    let (provider, endpoint, keys, rows) = large_pool_fixture(80, provider_config.clone());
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
    let mut routing_policy = routing_policy_with_allowed_keys([]);
    routing_policy.ranking_overlay.allowed_keys =
        (0..80).map(|index| format!("key-{index:05}")).collect();
    let mut cursor = PoolKeyCursor::new_with_routing_policy(
        PlannerAppState::new(&app),
        group,
        None,
        None,
        None,
        Some(&routing_policy),
    );

    let mut returned_key_ids = Vec::new();
    while let Some(candidate) = cursor.next_key().await {
        returned_key_ids.push(candidate.candidate.key_id);
    }

    assert_eq!(returned_key_ids.len(), 32);
    assert!(returned_key_ids.iter().any(|key_id| key_id == "key-00064"));
    assert!(returned_key_ids.iter().any(|key_id| key_id == "key-00079"));
    assert_eq!(cursor.scan.scanned_keys(), 80);
    assert_eq!(cursor.scan.budget_scanned_keys(), 80);
    assert_eq!(cursor.routing_allowed_key_offset, 80);
}

#[tokio::test]
async fn routing_allowed_keys_preserve_internal_priority_without_active_presets() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "scheduling_presets": [
                {"preset": "lru", "enabled": false}
            ],
            "score_top_n": 2,
            "score_fallback_scan_limit": 2
        }
    }));
    let (provider, endpoint, mut keys, mut rows) = large_pool_fixture(2, provider_config.clone());
    keys[0].internal_priority = 100;
    keys[1].internal_priority = 1;
    rows[0].key_internal_priority = 100;
    rows[1].key_internal_priority = 1;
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
    let routing_policy = routing_policy_with_allowed_keys(["key-00000", "key-00001"]);
    let mut cursor = PoolKeyCursor::new_with_routing_policy(
        PlannerAppState::new(&app),
        group,
        None,
        None,
        None,
        Some(&routing_policy),
    );

    let candidate = cursor
        .next_key()
        .await
        .expect("an allowed key should be schedulable");

    assert_eq!(candidate.candidate.key_id, "key-00001");
}
