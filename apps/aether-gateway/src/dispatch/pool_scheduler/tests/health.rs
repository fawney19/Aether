use super::*;

#[tokio::test]
async fn pool_scheduler_skips_invalid_and_exhausted_high_priority_hot_pool_before_fallback_provider(
) {
    let provider_config = Some(json!({
        "pool_advanced": {
            "probing_enabled": true,
            "skip_exhausted_accounts": true,
            "scheduling_presets": [
                {"preset": "single_account", "enabled": true}
            ]
        }
    }));
    let provider_a = sample_codex_pool_provider("provider-a", 0, provider_config.clone());
    let provider_b = sample_codex_pool_provider("provider-b", 10, provider_config.clone());
    let endpoint_a = sample_codex_pool_endpoint("provider-a", "endpoint-a");
    let endpoint_b = sample_codex_pool_endpoint("provider-b", "endpoint-b");

    let mut key_a_invalid = sample_codex_pool_key("provider-a", "key-a-invalid");
    key_a_invalid.oauth_invalid_at_unix_secs = Some(1_710_000_000);
    key_a_invalid.oauth_invalid_reason = Some("[OAUTH_EXPIRED] token invalidated".to_string());
    let exhausted_status_snapshot = json!({
        "quota": {
            "provider_type": "codex",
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
    });
    key_a_invalid.status_snapshot = Some(exhausted_status_snapshot.clone());
    let mut key_a_exhausted = sample_codex_pool_key("provider-a", "key-a-exhausted");
    key_a_exhausted.status_snapshot = Some(exhausted_status_snapshot);
    let key_b_ready = sample_codex_pool_key("provider-b", "key-b-ready");

    let rows = vec![
        sample_codex_pool_row("provider-a", "endpoint-a", "key-a-invalid", 0),
        sample_codex_pool_row("provider-a", "endpoint-a", "key-a-exhausted", 0),
        sample_codex_pool_row("provider-b", "endpoint-b", "key-b-ready", 10),
    ];

    let data_state =
        GatewayDataState::with_provider_catalog_and_minimal_candidate_selection_for_tests(
            Arc::new(InMemoryProviderCatalogReadRepository::seed(
                vec![provider_a, provider_b],
                vec![endpoint_a, endpoint_b],
                vec![key_a_invalid, key_a_exhausted, key_b_ready],
            )),
            Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(rows)),
        )
        .with_encryption_key_for_tests(aether_crypto::DEVELOPMENT_ENCRYPTION_KEY);
    let app = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(data_state);
    app.runtime_state
        .set_add(
            &provider_pool_quota_probe_active_members_key("provider-a"),
            "key-a-invalid",
        )
        .await
        .expect("provider-a hot member should insert");
    app.runtime_state
        .set_add(
            &provider_pool_quota_probe_active_members_key("provider-b"),
            "key-b-ready",
        )
        .await
        .expect("provider-b hot member should insert");

    let group_a = sample_codex_pool_group("provider-a", "endpoint-a", 0, provider_config.clone());
    let group_b = sample_codex_pool_group("provider-b", "endpoint-b", 10, provider_config);

    let (scheduled, skipped) = apply_local_execution_pool_scheduler(
        PlannerAppState::new(&app),
        vec![group_a, group_b],
        None,
        Some("gpt-5"),
        None,
    )
    .await;

    assert_eq!(
        scheduled
            .iter()
            .map(|item| item.candidate.key_id.as_str())
            .collect::<Vec<_>>(),
        vec!["key-b-ready"]
    );
    let skipped_pairs = skipped
        .iter()
        .map(|item| (item.candidate.key_id.as_str(), item.skip_reason))
        .collect::<Vec<_>>();
    assert!(skipped_pairs.contains(&("key-a-invalid", "pool_account_blocked")));
    assert!(skipped_pairs.contains(&(
        "key-a-exhausted",
        aether_scheduling_pool::POOL_ACCOUNT_EXHAUSTED_SKIP_REASON
    )));
}

#[tokio::test]
async fn pool_scheduler_skips_invalid_high_priority_hot_pool_account_even_with_remaining_quota() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "probing_enabled": true,
            "skip_exhausted_accounts": true,
            "scheduling_presets": [
                {"preset": "single_account", "enabled": true}
            ]
        }
    }));
    let provider_a = sample_codex_pool_provider("provider-a", 0, provider_config.clone());
    let provider_b = sample_codex_pool_provider("provider-b", 10, provider_config.clone());
    let endpoint_a = sample_codex_pool_endpoint("provider-a", "endpoint-a");
    let endpoint_b = sample_codex_pool_endpoint("provider-b", "endpoint-b");

    let mut key_a_invalid = sample_codex_pool_key("provider-a", "key-a-invalid");
    key_a_invalid.oauth_invalid_at_unix_secs = Some(1_710_000_000);
    key_a_invalid.oauth_invalid_reason = Some("[OAUTH_EXPIRED] token invalidated".to_string());
    key_a_invalid.status_snapshot = Some(json!({
        "quota": {
            "provider_type": "codex",
            "exhausted": false,
            "usage_ratio": 0.25,
            "windows": [
                {
                    "code": "daily",
                    "used_ratio": 0.25,
                    "remaining_ratio": 0.75
                }
            ]
        }
    }));
    let key_b_ready = sample_codex_pool_key("provider-b", "key-b-ready");

    let rows = vec![
        sample_codex_pool_row("provider-a", "endpoint-a", "key-a-invalid", 0),
        sample_codex_pool_row("provider-b", "endpoint-b", "key-b-ready", 10),
    ];

    let data_state =
        GatewayDataState::with_provider_catalog_and_minimal_candidate_selection_for_tests(
            Arc::new(InMemoryProviderCatalogReadRepository::seed(
                vec![provider_a, provider_b],
                vec![endpoint_a, endpoint_b],
                vec![key_a_invalid, key_b_ready],
            )),
            Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(rows)),
        )
        .with_encryption_key_for_tests(aether_crypto::DEVELOPMENT_ENCRYPTION_KEY);
    let app = AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(data_state);
    app.runtime_state
        .set_add(
            &provider_pool_quota_probe_active_members_key("provider-a"),
            "key-a-invalid",
        )
        .await
        .expect("provider-a hot member should insert");
    app.runtime_state
        .set_add(
            &provider_pool_quota_probe_active_members_key("provider-b"),
            "key-b-ready",
        )
        .await
        .expect("provider-b hot member should insert");

    let group_a = sample_codex_pool_group("provider-a", "endpoint-a", 0, provider_config.clone());
    let group_b = sample_codex_pool_group("provider-b", "endpoint-b", 10, provider_config);

    let (scheduled, skipped) = apply_local_execution_pool_scheduler(
        PlannerAppState::new(&app),
        vec![group_a, group_b],
        None,
        Some("gpt-5"),
        None,
    )
    .await;

    assert_eq!(
        scheduled
            .iter()
            .map(|item| item.candidate.key_id.as_str())
            .collect::<Vec<_>>(),
        vec!["key-b-ready"]
    );
    let skipped_pairs = skipped
        .iter()
        .map(|item| (item.candidate.key_id.as_str(), item.skip_reason))
        .collect::<Vec<_>>();
    assert!(skipped_pairs.contains(&("key-a-invalid", "pool_account_blocked")));
}
