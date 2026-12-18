use super::*;

#[test]
fn page_policies_are_isolated_across_providers_and_refresh_between_requests() {
    let candidates = || {
        [("a", "one"), ("b", "two"), ("a", "three")]
            .into_iter()
            .map(|(provider, key)| sample_eligible_candidate(provider, "endpoint", key, 10, None))
            .collect()
    };
    let config = |limit| {
        provider_pool_config_from_config_value(Some(&json!({
            "pool_advanced": {"cost_limit_per_key_tokens": limit}
        })))
        .unwrap()
    };
    let runtime = |keys: &[&str]| ProviderPoolRuntimeState {
        scheduling: aether_scheduling_pool::PoolRuntimeState {
            cost_window_usage_by_key: keys.iter().map(|key| (key.to_string(), 10)).collect(),
            ..Default::default()
        },
        ..ProviderPoolRuntimeState::default()
    };
    let providers = BTreeMap::from([
        ("a".into(), runtime(&["one", "three"])),
        ("b".into(), runtime(&["two"])),
    ]);
    for (limit_a, limit_b, expected) in [(10, 20, vec!["two"]), (20, 10, vec!["one", "three"])] {
        let outcome = apply_local_execution_pool_scheduler_with_runtime_map_outcome_and_configs(
            candidates(),
            &providers,
            &BTreeMap::new(),
            &BTreeMap::from([("a".into(), config(limit_a)), ("b".into(), config(limit_b))]),
        );
        assert_eq!(outcome.skipped.len(), 3 - expected.len());
        assert!(outcome
            .skipped
            .iter()
            .all(|item| item.skip_reason == "pool_cost_limit_reached"));
        assert_eq!(
            outcome
                .candidates
                .iter()
                .map(|item| item.candidate.key_id.as_str())
                .collect::<BTreeSet<_>>(),
            expected.into_iter().collect()
        );
        assert!(outcome.active_probe_seal_fallback_provider_ids.is_empty());
    }
}

#[test]
fn local_policies_do_not_leak_across_endpoints_of_the_same_provider() {
    let candidate = |endpoint, key, limit| {
        sample_eligible_candidate(
            "a",
            endpoint,
            key,
            10,
            Some(json!({
                "pool_advanced": {"cost_limit_per_key_tokens": limit}
            })),
        )
    };
    let runtime = ProviderPoolRuntimeState {
        scheduling: aether_scheduling_pool::PoolRuntimeState {
            cost_window_usage_by_key: BTreeMap::from([("one".into(), 10), ("two".into(), 10)]),
            ..Default::default()
        },
        ..ProviderPoolRuntimeState::default()
    };
    let (scheduled, skipped) = apply_local_execution_pool_scheduler_with_runtime_map(
        vec![
            candidate("first", "one", 10),
            candidate("second", "two", 20),
        ],
        &BTreeMap::from([("a".into(), runtime)]),
        &BTreeMap::new(),
    );
    assert_eq!((scheduled.len(), skipped.len()), (1, 1));
    assert_eq!(scheduled[0].candidate.key_id, "two");
    assert_eq!(skipped[0].candidate.key_id, "one");
    assert_eq!(skipped[0].skip_reason, "pool_cost_limit_reached");
}

#[tokio::test]
async fn scheduling_runtime_preserves_pool_ranking_and_cost_rejections() {
    let runtime = aether_runtime_state::RuntimeState::memory(
        aether_runtime_state::MemoryRuntimeStateConfig::default(),
    );
    let writer_config = provider_pool_config_from_config_value(Some(&json!({
        "pool_advanced": {
            "cost_limit_per_key_tokens": 100,
            "scheduling_presets": [
                {"preset": "cache_affinity", "enabled": true},
                {"preset": "latency_first", "enabled": true}
            ]
        }
    })))
    .expect("writer pool config");
    for (key_id, cost, latency) in [("key-a", 100, 10), ("key-b", 20, 100)] {
        record_provider_pool_success(
            &runtime,
            "provider-pool",
            key_id,
            &writer_config,
            Some(key_id),
            cost,
            Some(latency),
        )
        .await;
    }
    let key_ids = vec!["key-a".to_string(), "key-b".to_string()];
    for (preset, cost_limit) in [
        ("cache_affinity", None),
        ("priority_first", None),
        ("latency_first", None),
        ("cost_first", None),
        ("quota_balanced", None),
        ("latency_first", Some(100)),
    ] {
        let provider_config = json!({
            "pool_advanced": {
                "cost_limit_per_key_tokens": cost_limit,
                "scheduling_presets": [{"preset": preset, "enabled": true}]
            }
        });
        let pool_config = provider_pool_config_from_config_value(Some(&provider_config))
            .expect("reader pool config");
        let admin = read_admin_provider_pool_runtime_state(
            &runtime,
            "provider-pool",
            &key_ids,
            &pool_config,
            Some("key-a"),
        )
        .await;
        let scheduling = read_provider_pool_scheduling_runtime_state(
            &runtime,
            "provider-pool",
            &key_ids,
            &pool_config,
            Some("key-a"),
        )
        .await;
        let run = |snapshot| {
            let candidates = key_ids
                .iter()
                .map(|key_id| {
                    sample_eligible_candidate(
                        "provider-pool",
                        "endpoint-1",
                        key_id,
                        10,
                        Some(provider_config.clone()),
                    )
                })
                .collect();
            let (scheduled, skipped) = apply_local_execution_pool_scheduler_with_runtime_map(
                candidates,
                &BTreeMap::from([("provider-pool".to_string(), snapshot)]),
                &BTreeMap::new(),
            );
            (
                scheduled
                    .into_iter()
                    .map(|item| item.candidate.key_id)
                    .collect::<Vec<_>>(),
                skipped
                    .into_iter()
                    .map(|item| (item.candidate.key_id, item.skip_reason))
                    .collect::<Vec<_>>(),
            )
        };
        let expected = run(admin);
        let actual = run(scheduling);
        assert_eq!(
            actual, expected,
            "preset: {preset}, cost limit: {cost_limit:?}"
        );
        if cost_limit.is_some() {
            assert_eq!(actual.0, vec!["key-b"]);
            assert_eq!(
                actual.1,
                vec![("key-a".to_string(), "pool_cost_limit_reached")]
            );
        }
    }
}

#[test]
fn pool_scheduler_groups_interleaved_candidates_and_reorders_internal_keys() {
    let pool_first = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-pool-a",
        10,
        Some(json!({ "pool_advanced": { "lru_enabled": true } })),
    );
    let other = sample_eligible_candidate("provider-other", "endpoint-2", "key-other", 10, None);
    let pool_second = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-pool-b",
        10,
        Some(json!({ "pool_advanced": { "lru_enabled": true } })),
    );

    let mut runtime_by_provider = BTreeMap::new();
    runtime_by_provider.insert(
        "provider-pool".to_string(),
        ProviderPoolRuntimeState {
            scheduling: aether_scheduling_pool::PoolRuntimeState {
                lru_score_by_key: BTreeMap::from([
                    ("key-pool-a".to_string(), 20.0),
                    ("key-pool-b".to_string(), 10.0),
                ]),
                ..Default::default()
            },
            ..ProviderPoolRuntimeState::default()
        },
    );

    let (reordered, skipped) = apply_local_execution_pool_scheduler_with_runtime_map(
        vec![pool_first, other, pool_second],
        &runtime_by_provider,
        &BTreeMap::new(),
    );

    assert!(skipped.is_empty());
    assert_eq!(
        reordered
            .iter()
            .map(|item| item.candidate.key_id.as_str())
            .collect::<Vec<_>>(),
        vec!["key-pool-b", "key-pool-a", "key-other"]
    );
}

#[test]
fn pool_scheduler_uses_catalog_last_used_when_runtime_lru_is_missing() {
    let recent_key = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-recent",
        10,
        Some(json!({ "pool_advanced": { "lru_enabled": true } })),
    );
    let older_key = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-older",
        10,
        Some(json!({ "pool_advanced": { "lru_enabled": true } })),
    );

    let key_context_by_id = BTreeMap::from([
        (
            "key-recent".to_string(),
            PoolCatalogKeyContext {
                catalog_lru_score: Some(200.0),
                ..PoolCatalogKeyContext::default()
            },
        ),
        (
            "key-older".to_string(),
            PoolCatalogKeyContext {
                catalog_lru_score: Some(100.0),
                ..PoolCatalogKeyContext::default()
            },
        ),
    ]);

    let (reordered, skipped) = apply_local_execution_pool_scheduler_with_runtime_map(
        vec![recent_key, older_key],
        &BTreeMap::new(),
        &key_context_by_id,
    );

    assert!(skipped.is_empty());
    assert_eq!(
        reordered
            .iter()
            .map(|item| item.candidate.key_id.as_str())
            .collect::<Vec<_>>(),
        vec!["key-older", "key-recent"]
    );
}

#[test]
fn pool_scheduler_allows_quota_exhausted_key_when_ignored() {
    let exhausted = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-exhausted",
        10,
        Some(json!({ "pool_advanced": { "ignore_exhausted_accounts": true } })),
    );
    let contexts = BTreeMap::from([(
        "key-exhausted".to_string(),
        PoolCatalogKeyContext {
            quota_exhausted: true,
            ..PoolCatalogKeyContext::default()
        },
    )]);
    let (scheduled, skipped) = apply_local_execution_pool_scheduler_with_runtime_map(
        vec![exhausted],
        &BTreeMap::new(),
        &contexts,
    );
    assert_eq!(scheduled.len(), 1);
    assert!(skipped.is_empty());
}

#[test]
fn pool_scheduler_skips_quota_exhausted_key_when_flag_is_false() {
    let ready = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-ready",
        10,
        Some(json!({ "pool_advanced": {} })),
    );
    let exhausted = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-exhausted",
        10,
        Some(json!({ "pool_advanced": { "skip_exhausted_accounts": false } })),
    );
    let key_context_by_id = BTreeMap::from([
        ("key-ready".to_string(), PoolCatalogKeyContext::default()),
        (
            "key-exhausted".to_string(),
            PoolCatalogKeyContext {
                quota_exhausted: true,
                ..PoolCatalogKeyContext::default()
            },
        ),
    ]);

    let (scheduled, skipped) = apply_local_execution_pool_scheduler_with_runtime_map(
        vec![ready, exhausted],
        &BTreeMap::new(),
        &key_context_by_id,
    );

    assert_eq!(
        scheduled
            .iter()
            .map(|item| item.candidate.key_id.as_str())
            .collect::<Vec<_>>(),
        vec!["key-ready"]
    );
    assert_eq!(
        skipped
            .iter()
            .map(|item| (item.candidate.key_id.as_str(), item.skip_reason))
            .collect::<Vec<_>>(),
        vec![("key-exhausted", POOL_ACCOUNT_EXHAUSTED_SKIP_REASON)]
    );
}

#[test]
fn pool_scheduler_attaches_group_and_pool_metadata_to_ranked_candidates() {
    let pool_first = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-pool-a",
        10,
        Some(json!({ "pool_advanced": { "lru_enabled": true } })),
    );
    let other = sample_eligible_candidate("provider-other", "endpoint-2", "key-other", 10, None);
    let pool_second = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-pool-b",
        10,
        Some(json!({ "pool_advanced": { "lru_enabled": true } })),
    );

    let mut runtime_by_provider = BTreeMap::new();
    runtime_by_provider.insert(
        "provider-pool".to_string(),
        ProviderPoolRuntimeState {
            scheduling: aether_scheduling_pool::PoolRuntimeState {
                lru_score_by_key: BTreeMap::from([
                    ("key-pool-a".to_string(), 20.0),
                    ("key-pool-b".to_string(), 10.0),
                ]),
                ..Default::default()
            },
            ..ProviderPoolRuntimeState::default()
        },
    );

    let (reordered, skipped) = apply_local_execution_pool_scheduler_with_runtime_map(
        vec![pool_first, other, pool_second],
        &runtime_by_provider,
        &BTreeMap::new(),
    );

    assert!(skipped.is_empty());
    assert_eq!(reordered.len(), 3);
    assert_eq!(
        reordered[0].orchestration,
        LocalExecutionCandidateMetadata {
            candidate_group_id: Some(
                "provider=provider-pool|endpoint=endpoint-1|model=model-1|selected_model=gpt-5|api_format=openai:chat|singleton_key=*"
                    .to_string(),
            ),
            pool_key_index: Some(0),
            pool_key_lease: None,
            scheduler_affinity_epoch: None,
            sticky_key_attempts: None,
        }
    );
    assert_eq!(reordered[1].orchestration.pool_key_index, Some(1));
    assert_eq!(
        reordered[1].orchestration.candidate_group_id,
        reordered[0].orchestration.candidate_group_id
    );
    assert_eq!(
        reordered[2].orchestration,
        LocalExecutionCandidateMetadata {
            candidate_group_id: Some(
                "provider=provider-other|endpoint=endpoint-2|model=model-1|selected_model=gpt-5|api_format=openai:chat|singleton_key=key-other"
                    .to_string(),
            ),
            pool_key_index: None,
            pool_key_lease: None,
            scheduler_affinity_epoch: None,
            sticky_key_attempts: None,
        }
    );
}

#[test]
fn pool_scheduler_promotes_sticky_hit_before_lru_secondary_order() {
    let key_a = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-a",
        10,
        Some(json!({
            "pool_advanced": {
                "scheduling_presets": [{
                    "preset": "cache_affinity",
                    "enabled": true,
                    "mode": "lru"
                }]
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
                "scheduling_presets": [{
                    "preset": "cache_affinity",
                    "enabled": true,
                    "mode": "lru"
                }]
            }
        })),
    );

    let mut runtime_by_provider = BTreeMap::new();
    runtime_by_provider.insert(
        "provider-pool".to_string(),
        ProviderPoolRuntimeState {
            scheduling: aether_scheduling_pool::PoolRuntimeState {
                sticky_bound_key_id: Some("key-a".to_string()),

                lru_score_by_key: BTreeMap::from([
                    ("key-a".to_string(), 50.0),
                    ("key-b".to_string(), 10.0),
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
fn cache_affinity_secondary_modes_select_distinct_candidate_orders() {
    for (mode, expected) in [
        ("single_account", StoredPoolKeyCandidateOrder::SingleAccount),
        ("lru", StoredPoolKeyCandidateOrder::Lru),
    ] {
        let group = sample_eligible_candidate(
            "provider-pool",
            "endpoint-1",
            "key-a",
            10,
            Some(json!({
                "pool_advanced": {
                    "scheduling_presets": [{
                        "preset": "cache_affinity",
                        "enabled": true,
                        "mode": mode
                    }]
                }
            })),
        );
        let config = pool_config_for_candidate(&group).expect("pool config should parse");

        assert!(provider_pool_cache_affinity_enabled(&config));
        assert_eq!(
            pool_key_candidate_order_for_group(&group, Some(&config)),
            expected
        );
    }
}

#[test]
fn pool_scheduler_ignores_sticky_hit_without_cache_affinity() {
    let key_a = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-a",
        10,
        Some(json!({
            "pool_advanced": {
                "scheduling_presets": [{"preset": "quota_balanced", "enabled": true}]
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
                "scheduling_presets": [{"preset": "quota_balanced", "enabled": true}]
            }
        })),
    );

    let runtime_by_provider = BTreeMap::from([(
        "provider-pool".to_string(),
        ProviderPoolRuntimeState {
            scheduling: aether_scheduling_pool::PoolRuntimeState {
                sticky_bound_key_id: Some("key-a".to_string()),
                ..Default::default()
            },
            ..ProviderPoolRuntimeState::default()
        },
    )]);

    let (reordered, skipped) = apply_local_execution_pool_scheduler_with_runtime_map(
        vec![key_b, key_a],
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
fn pool_scheduler_skips_cooldown_and_cost_exhausted_keys() {
    let key_ready = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-ready",
        10,
        Some(json!({
            "pool_advanced": {
                "cost_limit_per_key_tokens": 100
            }
        })),
    );
    let key_cooldown = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-cooldown",
        10,
        Some(json!({
            "pool_advanced": {
                "cost_limit_per_key_tokens": 100
            }
        })),
    );
    let key_cost = sample_eligible_candidate(
        "provider-pool",
        "endpoint-1",
        "key-cost",
        10,
        Some(json!({
            "pool_advanced": {
                "cost_limit_per_key_tokens": 100
            }
        })),
    );

    let mut runtime_by_provider = BTreeMap::new();
    runtime_by_provider.insert(
        "provider-pool".to_string(),
        ProviderPoolRuntimeState {
            scheduling: aether_scheduling_pool::PoolRuntimeState {
                cooldown_reason_by_key: BTreeMap::from([(
                    "key-cooldown".to_string(),
                    "429".to_string(),
                )]),

                cost_window_usage_by_key: BTreeMap::from([("key-cost".to_string(), 100)]),
                ..Default::default()
            },
            ..ProviderPoolRuntimeState::default()
        },
    );

    let (reordered, skipped) = apply_local_execution_pool_scheduler_with_runtime_map(
        vec![key_ready, key_cooldown, key_cost],
        &runtime_by_provider,
        &BTreeMap::new(),
    );

    assert_eq!(
        reordered
            .iter()
            .map(|item| item.candidate.key_id.as_str())
            .collect::<Vec<_>>(),
        vec!["key-ready"]
    );
    assert_eq!(
        skipped
            .iter()
            .map(|item| (item.candidate.key_id.as_str(), item.skip_reason))
            .collect::<Vec<_>>(),
        vec![
            ("key-cooldown", "pool_cooldown"),
            ("key-cost", "pool_cost_limit_reached"),
        ]
    );
}
