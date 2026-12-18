use super::*;

#[test]
fn pool_scheduler_applies_distribution_mode_before_strategy_presets() {
    let key_a = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-a",
        50,
        Some(json!({
            "pool_advanced": {
                "scheduling_presets": [
                    {"preset": "cache_affinity", "enabled": true},
                    {"preset": "priority_first", "enabled": true}
                ]
            }
        })),
    );
    let key_b = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-b",
        10,
        Some(json!({
            "pool_advanced": {
                "scheduling_presets": [
                    {"preset": "cache_affinity", "enabled": true},
                    {"preset": "priority_first", "enabled": true}
                ]
            }
        })),
    );

    let mut runtime_by_provider = BTreeMap::new();
    runtime_by_provider.insert(
        "provider-pool".to_string(),
        ProviderPoolRuntimeState {
            scheduling: aether_scheduling_pool::PoolRuntimeState {
                lru_score_by_key: BTreeMap::from([
                    ("key-a".to_string(), 100.0),
                    ("key-b".to_string(), 5.0),
                ]),
                ..Default::default()
            },
            ..ProviderPoolRuntimeState::default()
        },
    );

    let (reordered, skipped) = apply_local_execution_pool_scheduler_with_runtime_map(
        vec![key_a, key_b],
        &runtime_by_provider,
        &BTreeMap::new(),
    );

    assert!(skipped.is_empty());
    assert_eq!(
        reordered
            .iter()
            .map(|item| item.candidate.key_id.as_str())
            .collect::<Vec<_>>(),
        vec!["key-a", "key-b"]
    );
}

#[test]
fn pool_scheduler_uses_plan_preset_with_catalog_context() {
    let key_free = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-free",
        10,
        Some(json!({
            "pool_advanced": {
                "scheduling_presets": [{"preset": "plus_first", "enabled": true}]
            }
        })),
    );
    let key_plus = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-plus",
        10,
        Some(json!({
            "pool_advanced": {
                "scheduling_presets": [{"preset": "plus_first", "enabled": true}]
            }
        })),
    );

    let key_context_by_id = BTreeMap::from([
        (
            "key-free".to_string(),
            PoolCatalogKeyContext {
                plan_tier: Some("free".to_string()),
                ..PoolCatalogKeyContext::default()
            },
        ),
        (
            "key-plus".to_string(),
            PoolCatalogKeyContext {
                plan_tier: Some("plus".to_string()),
                ..PoolCatalogKeyContext::default()
            },
        ),
    ]);

    let (reordered, skipped) = apply_local_execution_pool_scheduler_with_runtime_map(
        vec![key_free, key_plus],
        &BTreeMap::new(),
        &key_context_by_id,
    );

    assert!(skipped.is_empty());
    assert_eq!(
        reordered
            .iter()
            .map(|item| item.candidate.key_id.as_str())
            .collect::<Vec<_>>(),
        vec!["key-plus", "key-free"]
    );
}

#[test]
fn pool_scheduler_plus_first_treats_plus_and_pro_as_top_tier() {
    let key_plus = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-plus",
        10,
        Some(json!({
            "pool_advanced": {
                "scheduling_presets": [{"preset": "plus_first", "enabled": true}]
            }
        })),
    );
    let key_pro = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-pro",
        10,
        Some(json!({
            "pool_advanced": {
                "scheduling_presets": [{"preset": "plus_first", "enabled": true}]
            }
        })),
    );
    let key_team = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-team",
        10,
        Some(json!({
            "pool_advanced": {
                "scheduling_presets": [{"preset": "plus_first", "enabled": true}]
            }
        })),
    );

    let key_context_by_id = BTreeMap::from([
        (
            "key-plus".to_string(),
            PoolCatalogKeyContext {
                plan_tier: Some("plus".to_string()),
                catalog_lru_score: Some(300.0),
                ..PoolCatalogKeyContext::default()
            },
        ),
        (
            "key-pro".to_string(),
            PoolCatalogKeyContext {
                plan_tier: Some("pro".to_string()),
                catalog_lru_score: Some(100.0),
                ..PoolCatalogKeyContext::default()
            },
        ),
        (
            "key-team".to_string(),
            PoolCatalogKeyContext {
                plan_tier: Some("team".to_string()),
                catalog_lru_score: Some(50.0),
                ..PoolCatalogKeyContext::default()
            },
        ),
    ]);

    let (reordered, skipped) = apply_local_execution_pool_scheduler_with_runtime_map(
        vec![key_plus, key_pro, key_team],
        &BTreeMap::new(),
        &key_context_by_id,
    );

    assert!(skipped.is_empty());
    assert_eq!(
        reordered
            .iter()
            .map(|item| item.candidate.key_id.as_str())
            .collect::<Vec<_>>(),
        vec!["key-pro", "key-plus", "key-team"]
    );
}

#[test]
fn pool_scheduler_supports_pro_first_plan_preset() {
    let key_plus = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-plus",
        10,
        Some(json!({
            "pool_advanced": {
                "scheduling_presets": [{"preset": "pro_first", "enabled": true}]
            }
        })),
    );
    let key_pro = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-pro",
        10,
        Some(json!({
            "pool_advanced": {
                "scheduling_presets": [{"preset": "pro_first", "enabled": true}]
            }
        })),
    );
    let key_team = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-team",
        10,
        Some(json!({
            "pool_advanced": {
                "scheduling_presets": [{"preset": "pro_first", "enabled": true}]
            }
        })),
    );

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
        (
            "key-team".to_string(),
            PoolCatalogKeyContext {
                plan_tier: Some("team".to_string()),
                ..PoolCatalogKeyContext::default()
            },
        ),
    ]);

    let (reordered, skipped) = apply_local_execution_pool_scheduler_with_runtime_map(
        vec![key_plus, key_team, key_pro],
        &BTreeMap::new(),
        &key_context_by_id,
    );

    assert!(skipped.is_empty());
    assert_eq!(
        reordered
            .iter()
            .map(|item| item.candidate.key_id.as_str())
            .collect::<Vec<_>>(),
        vec!["key-pro", "key-plus", "key-team"]
    );
}

#[test]
fn pool_scheduler_defaults_empty_pool_advanced_to_cache_affinity() {
    let key_a = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-a",
        10,
        Some(json!({ "pool_advanced": {} })),
    );
    let key_b = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-b",
        10,
        Some(json!({ "pool_advanced": {} })),
    );

    let runtime_by_provider = BTreeMap::from([(
        "provider-pool".to_string(),
        ProviderPoolRuntimeState {
            scheduling: aether_scheduling_pool::PoolRuntimeState {
                lru_score_by_key: BTreeMap::from([
                    ("key-a".to_string(), 10.0),
                    ("key-b".to_string(), 200.0),
                ]),
                ..Default::default()
            },
            ..ProviderPoolRuntimeState::default()
        },
    )]);

    let (reordered, skipped) = apply_local_execution_pool_scheduler_with_runtime_map(
        vec![key_a, key_b],
        &runtime_by_provider,
        &BTreeMap::new(),
    );

    assert!(skipped.is_empty());
    assert_eq!(
        reordered
            .iter()
            .map(|item| item.candidate.key_id.as_str())
            .collect::<Vec<_>>(),
        vec!["key-b", "key-a"]
    );
}

#[test]
fn normalizes_distribution_mode_before_strategy_presets() {
    let presets = ProviderPoolService::with_builtin_adapters()
        .normalize_scheduling_presets(
            "openai",
            &[
                PoolSchedulingPreset {
                    preset: "lru".to_string(),
                    enabled: false,
                    mode: None,
                },
                PoolSchedulingPreset {
                    preset: "single_account".to_string(),
                    enabled: true,
                    mode: None,
                },
                PoolSchedulingPreset {
                    preset: "cache_affinity".to_string(),
                    enabled: true,
                    mode: None,
                },
                PoolSchedulingPreset {
                    preset: "priority_first".to_string(),
                    enabled: true,
                    mode: None,
                },
            ],
        )
        .into_iter()
        .map(|preset| preset.preset)
        .collect::<Vec<_>>();

    assert_eq!(presets, ["single_account", "priority_first"]);
}
