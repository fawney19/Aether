use super::*;

#[test]
fn pool_key_cursor_uses_distribution_order_for_page_queries() {
    let app = AppState::new().expect("state should build");
    let load_balance_group = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "pool-group",
        10,
        Some(json!({
            "pool_advanced": {
                "scheduling_presets": [
                    {"preset": "load_balance", "enabled": true},
                    {"preset": "priority_first", "enabled": true}
                ]
            }
        })),
    );
    let load_balance_cursor = PoolKeyCursor::new(
        PlannerAppState::new(&app),
        load_balance_group,
        None,
        None,
        None,
    );
    assert!(matches!(
        load_balance_cursor.pool_key_order,
        StoredPoolKeyCandidateOrder::LoadBalance { ref seed } if !seed.is_empty()
    ));

    let lru_group = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "pool-group",
        10,
        Some(json!({ "pool_advanced": { "lru_enabled": true } })),
    );
    let lru_cursor = PoolKeyCursor::new(PlannerAppState::new(&app), lru_group, None, None, None);
    assert_eq!(lru_cursor.pool_key_order, StoredPoolKeyCandidateOrder::Lru);
}

#[test]
fn routing_pool_override_is_effective_for_page_scheduling_and_sticky_mode() {
    let base_config = Some(json!({
        "pool_advanced": {
            "scheduling_presets": [{"preset": "plus_first", "enabled": true}]
        }
    }));
    let key_plus = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-plus",
        10,
        base_config.clone(),
    );
    let key_pro =
        sample_eligible_candidate("provider-pool", "endpoint-1", "key-pro", 10, base_config);
    let mut routing_policy = routing_policy_with_allowed_keys([]);
    routing_policy.pool_policy_overrides.insert(
        "provider-pool".to_string(),
        RoutingPoolPolicyOverride {
            scheduling_presets: vec![RoutingSchedulingPreset {
                preset: "pro_first".to_string(),
                enabled: true,
                mode: Some("pro_only".to_string()),
            }],
        },
    );
    let effective_config = effective_pool_config_for_group(&key_plus, Some(&routing_policy))
        .expect("effective pool config should parse");
    let effective_configs = BTreeMap::from([("provider-pool".to_string(), effective_config)]);
    let key_context_by_id = BTreeMap::from([
        (
            "key-plus".to_string(),
            PoolCatalogKeyContext {
                plan_tier: Some("plus".to_string()),
                ..PoolCatalogKeyContext::default()
            },
        ),
        (
            "key-pro".to_string(),
            PoolCatalogKeyContext {
                plan_tier: Some("pro".to_string()),
                ..PoolCatalogKeyContext::default()
            },
        ),
    ]);

    let outcome = apply_local_execution_pool_scheduler_with_runtime_map_outcome_and_configs(
        vec![key_plus, key_pro],
        &BTreeMap::new(),
        &key_context_by_id,
        &effective_configs,
    );

    assert!(outcome.skipped.is_empty());
    assert_eq!(
        outcome
            .candidates
            .iter()
            .map(|candidate| candidate.candidate.key_id.as_str())
            .collect::<Vec<_>>(),
        ["key-pro", "key-plus"]
    );

    let app = AppState::new().expect("state should build");
    let cache_affinity_group = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "pool-group",
        10,
        Some(json!({
            "pool_advanced": {
                "scheduling_presets": [{"preset": "load_balance", "enabled": true}]
            }
        })),
    );
    routing_policy.pool_policy_overrides.insert(
        "provider-pool".to_string(),
        RoutingPoolPolicyOverride {
            scheduling_presets: vec![RoutingSchedulingPreset {
                preset: "cache_affinity".to_string(),
                enabled: true,
                mode: None,
            }],
        },
    );
    let cursor = PoolKeyCursor::new_with_routing_policy(
        PlannerAppState::new(&app),
        cache_affinity_group,
        None,
        None,
        None,
        Some(&routing_policy),
    );
    assert!(provider_pool_cache_affinity_enabled(
        cursor
            .effective_pool_config
            .as_ref()
            .expect("effective config should exist")
    ));
}

#[test]
fn routing_pool_lru_override_recomputes_derived_lru_state() {
    let group = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "pool-group",
        10,
        Some(json!({
            "pool_advanced": {
                "scheduling_presets": [
                    {"preset": "cache_affinity", "enabled": true}
                ]
            }
        })),
    );
    let mut routing_policy = routing_policy_with_allowed_keys([]);
    routing_policy.pool_policy_overrides.insert(
        "provider-pool".to_string(),
        RoutingPoolPolicyOverride {
            scheduling_presets: vec![RoutingSchedulingPreset {
                preset: "lru".to_string(),
                enabled: true,
                mode: None,
            }],
        },
    );

    let effective_config = effective_pool_config_for_group(&group, Some(&routing_policy))
        .expect("effective pool config should parse");

    assert!(effective_config.lru_enabled);
    assert_eq!(
        pool_key_candidate_order_for_group(&group, Some(&effective_config)),
        StoredPoolKeyCandidateOrder::Lru
    );
}
