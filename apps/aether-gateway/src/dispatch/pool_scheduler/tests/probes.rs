use super::*;

#[test]
fn off_page_probe_members_preserve_seal_fallback_and_avoid_unneeded_bursts() {
    let candidate = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "cold",
        10,
        Some(json!({"pool_advanced":{"probing_enabled":true}})),
    );
    let config = pool_config_for_candidate(&candidate).unwrap();
    let runtime = ProviderPoolRuntimeState {
        active_probe_off_page: 512,
        provider_desired_hot: 512,
        ..ProviderPoolRuntimeState::default()
    };
    assert!(!should_trigger_active_probe_burst_for_request(
        &config, &runtime
    ));
    let outcome = apply_local_execution_pool_scheduler_with_runtime_map_outcome(
        vec![candidate],
        &BTreeMap::from([("provider-pool".to_string(), runtime)]),
        &BTreeMap::new(),
    );
    assert_eq!(outcome.candidates.len(), 1);
    assert_eq!(outcome.candidates[0].candidate.key_id, "cold");
    assert!(outcome
        .active_probe_seal_fallback_provider_ids
        .contains("provider-pool"));
}

#[test]
fn pool_scheduler_uses_only_active_probe_members_when_active_probe_enabled() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "probing_enabled": true
        }
    }));
    let key_active = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-active",
        10,
        provider_config.clone(),
    );
    let key_sealed = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-sealed",
        10,
        provider_config,
    );

    let runtime_by_provider = BTreeMap::from([(
        "provider-pool".to_string(),
        ProviderPoolRuntimeState {
            active_probe_member_ids: BTreeSet::from(["key-active".to_string()]),
            ..ProviderPoolRuntimeState::default()
        },
    )]);

    let (scheduled, skipped) = apply_local_execution_pool_scheduler_with_runtime_map(
        vec![key_sealed, key_active],
        &runtime_by_provider,
        &BTreeMap::new(),
    );

    assert_eq!(
        scheduled
            .iter()
            .map(|item| item.candidate.key_id.as_str())
            .collect::<Vec<_>>(),
        vec!["key-active"]
    );
    assert_eq!(
        skipped
            .iter()
            .map(|item| (item.candidate.key_id.as_str(), item.skip_reason))
            .collect::<Vec<_>>(),
        vec![("key-sealed", POOL_ACTIVE_PROBE_SEALED_SKIP_REASON)]
    );
}

#[test]
fn pool_scheduler_falls_back_when_active_probe_members_are_unschedulable() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "probing_enabled": true
        }
    }));
    let key_hot = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-hot",
        10,
        provider_config.clone(),
    );
    let key_cold = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-cold",
        10,
        provider_config,
    );

    let runtime_by_provider = BTreeMap::from([(
        "provider-pool".to_string(),
        ProviderPoolRuntimeState {
            scheduling: aether_scheduling_pool::PoolRuntimeState {
                cooldown_reason_by_key: BTreeMap::from([(
                    "key-hot".to_string(),
                    "429".to_string(),
                )]),
                ..Default::default()
            },

            active_probe_member_ids: BTreeSet::from(["key-hot".to_string()]),
            provider_desired_hot: 1,
            ..ProviderPoolRuntimeState::default()
        },
    )]);

    let outcome = apply_local_execution_pool_scheduler_with_runtime_map_outcome(
        vec![key_hot, key_cold],
        &runtime_by_provider,
        &BTreeMap::new(),
    );
    let scheduled = outcome.candidates;
    let skipped = outcome.skipped;

    assert_eq!(
        scheduled
            .iter()
            .map(|item| item.candidate.key_id.as_str())
            .collect::<Vec<_>>(),
        vec!["key-cold"]
    );
    assert_eq!(
        skipped
            .iter()
            .map(|item| (item.candidate.key_id.as_str(), item.skip_reason))
            .collect::<Vec<_>>(),
        vec![("key-hot", "pool_cooldown")]
    );
    assert_eq!(
        outcome
            .active_probe_evicted_members_by_provider
            .get("provider-pool"),
        Some(&BTreeSet::from(["key-hot".to_string()]))
    );
}

#[test]
fn pool_scheduler_prunes_cold_active_probe_members_before_scheduling() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "probing_enabled": true
        }
    }));
    let key_hot = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-hot",
        10,
        provider_config,
    );
    let mut runtime_by_provider = BTreeMap::from([(
        "provider-pool".to_string(),
        ProviderPoolRuntimeState {
            scheduling: aether_scheduling_pool::PoolRuntimeState {
                cooldown_reason_by_key: BTreeMap::from([(
                    "key-hot".to_string(),
                    "429".to_string(),
                )]),
                ..Default::default()
            },

            active_probe_member_ids: BTreeSet::from(["key-hot".to_string()]),
            provider_desired_hot: 1,
            ..ProviderPoolRuntimeState::default()
        },
    )]);

    let evicted = prune_unschedulable_active_probe_members_for_request(
        &mut runtime_by_provider,
        &[key_hot],
        &BTreeMap::new(),
    );

    assert_eq!(
        evicted.get("provider-pool"),
        Some(&BTreeSet::from(["key-hot".to_string()]))
    );
    assert!(runtime_by_provider
        .get("provider-pool")
        .expect("runtime should exist")
        .active_probe_member_ids
        .is_empty());
}

#[tokio::test]
async fn pool_scheduler_removes_unschedulable_member_from_active_probe_set() {
    let app = AppState::new().expect("state should build");
    let set_key = provider_pool_quota_probe_active_members_key("provider-pool");
    app.runtime_state
        .set_add(&set_key, "key-hot")
        .await
        .expect("active member should insert");

    remove_active_probe_members_for_request(
        PlannerAppState::new(&app),
        &BTreeMap::from([(
            "provider-pool".to_string(),
            BTreeSet::from(["key-hot".to_string()]),
        )]),
    )
    .await;

    let members = app
        .runtime_state
        .set_members(&set_key)
        .await
        .expect("active members should read");
    assert!(members.is_empty());
}

#[test]
fn pool_scheduler_allows_cold_start_when_active_probe_pool_is_empty() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "probing_enabled": true
        }
    }));
    let key_a = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-a",
        10,
        provider_config.clone(),
    );
    let key_b =
        sample_eligible_candidate("provider-pool", "endpoint-1", "key-b", 10, provider_config);

    let runtime_by_provider = BTreeMap::from([(
        "provider-pool".to_string(),
        ProviderPoolRuntimeState::default(),
    )]);

    let (scheduled, skipped) = apply_local_execution_pool_scheduler_with_runtime_map(
        vec![key_a, key_b],
        &runtime_by_provider,
        &BTreeMap::new(),
    );

    assert_eq!(
        scheduled
            .iter()
            .map(|item| item.candidate.key_id.as_str())
            .collect::<Vec<_>>(),
        vec!["key-a", "key-b"]
    );
    assert_eq!(
        skipped
            .iter()
            .map(|item| (item.candidate.key_id.as_str(), item.skip_reason))
            .collect::<Vec<_>>(),
        Vec::<(&str, &str)>::new()
    );
}

#[test]
fn pool_scheduler_triggers_burst_when_auto_hot_target_has_gap() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "probing_enabled": true
        }
    }));
    let candidate =
        sample_eligible_candidate("provider-pool", "endpoint-1", "key-a", 10, provider_config);
    let pool_config = pool_config_for_candidate(&candidate).expect("pool config should parse");
    let runtime = ProviderPoolRuntimeState {
        active_probe_member_ids: BTreeSet::from(["key-a".to_string()]),
        provider_desired_hot: 3,
        ..ProviderPoolRuntimeState::default()
    };

    assert!(should_trigger_active_probe_burst_for_request(
        &pool_config,
        &runtime
    ));
}

#[test]
fn pool_scheduler_ignores_legacy_threshold_fields_for_burst_target() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "probing_enabled": true,
            "probing_target_percent": 60,
            "probing_target_count": 10
        }
    }));
    let candidate =
        sample_eligible_candidate("provider-pool", "endpoint-1", "key-a", 10, provider_config);
    let pool_config = pool_config_for_candidate(&candidate).expect("pool config should parse");
    let runtime = ProviderPoolRuntimeState {
        active_probe_member_ids: BTreeSet::from(["key-a".to_string(), "key-b".to_string()]),
        provider_desired_hot: 2,
        ..ProviderPoolRuntimeState::default()
    };

    assert!(!should_trigger_active_probe_burst_for_request(
        &pool_config,
        &runtime
    ));
}

#[test]
fn pool_scheduler_skips_burst_when_active_probe_target_is_met() {
    let provider_config = Some(json!({
        "pool_advanced": {
            "probing_enabled": true,
            "probing_target_count": 1
        }
    }));
    let candidate =
        sample_eligible_candidate("provider-pool", "endpoint-1", "key-a", 10, provider_config);
    let pool_config = pool_config_for_candidate(&candidate).expect("pool config should parse");
    let runtime = ProviderPoolRuntimeState {
        active_probe_member_ids: BTreeSet::from(["key-a".to_string()]),
        provider_desired_hot: 1,
        ..ProviderPoolRuntimeState::default()
    };

    assert!(!should_trigger_active_probe_burst_for_request(
        &pool_config,
        &runtime
    ));
}
