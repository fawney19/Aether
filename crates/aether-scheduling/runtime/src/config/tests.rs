use super::{
    parse_probe_limit, provider_pool_cache_affinity_enabled, provider_pool_config,
    provider_pool_config_from_config_value,
};
use aether_provider_catalog::repository::StoredProviderCatalogProvider;
use serde_json::json;

#[test]
fn probe_limit_preserves_explicit_zero_and_unlimited_default() {
    for raw in [None, Some(""), Some("-1"), Some("invalid")] {
        assert_eq!(parse_probe_limit(raw), usize::MAX);
    }
    assert_eq!(parse_probe_limit(Some("0")), 0);
    assert_eq!(parse_probe_limit(Some(" 256 ")), 256);
}

fn sample_provider(config: serde_json::Value) -> StoredProviderCatalogProvider {
    StoredProviderCatalogProvider::new(
        "provider-1".to_string(),
        "provider-1".to_string(),
        Some("https://example.com".to_string()),
        "codex".to_string(),
    )
    .expect("provider should build")
    .with_transport_fields(
        true,
        false,
        false,
        None,
        None,
        None,
        None,
        None,
        Some(config),
    )
}

#[test]
fn parses_ignore_exhausted_accounts_with_default_off() {
    for ignore in [false, true] {
        let provider = sample_provider(json!({
            "pool_advanced": {
                "ignore_exhausted_accounts": ignore,
                "skip_exhausted_accounts": true
            }
        }));
        let config = provider_pool_config(&provider).expect("pool config should exist");
        assert_eq!(config.skip_exhausted_accounts, !ignore);
    }
}

#[test]
fn defaults_skip_exhausted_accounts_to_true() {
    let provider = sample_provider(json!({ "pool_advanced": {} }));
    let config = provider_pool_config(&provider).expect("pool config should exist");

    assert!(config.skip_exhausted_accounts);
    assert!(!config.reserve_minimum_quota);
}

#[test]
fn parses_reserve_minimum_quota_independently_of_skip_exhausted_accounts() {
    for enabled in [false, true] {
        let provider = sample_provider(json!({
            "pool_advanced": {
                "reserve_minimum_quota": enabled,
                "skip_exhausted_accounts": false
            }
        }));
        let config = provider_pool_config(&provider).expect("pool config should exist");
        assert_eq!(config.reserve_minimum_quota, enabled);
        assert!(config.skip_exhausted_accounts);
    }
}

#[test]
fn parses_skip_exhausted_accounts_from_pool_advanced() {
    let provider = sample_provider(json!({
        "pool_advanced": {
            "skip_exhausted_accounts": true,
            "lru_enabled": true,
            "sticky_session_ttl_seconds": 600,
            "latency_window_seconds": 900,
            "latency_sample_limit": 75,
            "cost_window_seconds": 7200,
            "cost_limit_per_key_tokens": 12000,
            "rate_limit_cooldown_seconds": 420,
            "overload_cooldown_seconds": 45,
            "probing_enabled": true,
            "probing_target_percent": 25,
            "probing_target_count": 3,
            "probe_concurrency": 6,
            "account_self_check_enabled": true,
            "account_self_check_interval_minutes": 90,
            "account_self_check_concurrency": 5,
            "score_top_n": 256,
            "score_fallback_scan_limit": 2048,
            "score_rules": {
                "weights": {
                    "manual_priority": 0.4,
                    "health": 0.2,
                    "probe_freshness": 0.2,
                    "quota_remaining": 0.1,
                    "latency": 0.05,
                    "cost_lru": 0.05
                },
                "probe_freshness_ttl_seconds": 1200,
                "unschedulable_score_cap": 0.03,
                "probe_failure_penalty": 0.08,
                "request_failure_penalty": 0.01,
                "probe_failure_cooldown_threshold": 2
            },
            "stream_timeout_threshold": 4,
            "stream_timeout_window_seconds": 900,
            "stream_timeout_cooldown_seconds": 180
        }
    }));
    let config = provider_pool_config(&provider).expect("pool config should exist");

    assert!(config.skip_exhausted_accounts);
    assert!(config.lru_enabled);
    assert_eq!(config.sticky_session_ttl_seconds, 600);
    assert_eq!(config.latency_window_seconds, 900);
    assert_eq!(config.latency_sample_limit, 75);
    assert_eq!(config.cost_window_seconds, 7200);
    assert_eq!(config.cost_limit_per_key_tokens, Some(12_000));
    assert_eq!(config.rate_limit_cooldown_seconds, 420);
    assert_eq!(config.overload_cooldown_seconds, 45);
    assert!(config.probing_enabled);
    assert_eq!(config.probing_target_percent, Some(25.0));
    assert_eq!(config.probing_target_count, Some(3));
    assert_eq!(config.probe_concurrency, 6);
    assert!(config.account_self_check_enabled);
    assert_eq!(config.account_self_check_interval_minutes, 90);
    assert_eq!(config.account_self_check_concurrency, 5);
    assert_eq!(config.score_top_n, 256);
    assert_eq!(config.score_fallback_scan_limit, 2048);
    assert_eq!(config.score_rules.weights.manual_priority, 0.4);
    assert_eq!(config.score_rules.weights.health, 0.2);
    assert_eq!(config.score_rules.probe_freshness_ttl_seconds, 1200);
    assert_eq!(config.score_rules.unschedulable_score_cap, 0.03);
    assert_eq!(config.score_rules.probe_failure_penalty, 0.08);
    assert_eq!(config.score_rules.request_failure_penalty, 0.01);
    assert_eq!(config.score_rules.probe_failure_cooldown_threshold, 2);
    assert_eq!(config.stream_timeout_threshold, 4);
    assert_eq!(config.stream_timeout_window_seconds, 900);
    assert_eq!(config.stream_timeout_cooldown_seconds, 180);
}

#[test]
fn ignores_legacy_pool_quota_probe_interval() {
    let provider = sample_provider(json!({
        "pool_advanced": {
            "probing_enabled": true,
            "probing_interval_minutes": 2000,
        }
    }));
    let config = provider_pool_config(&provider).expect("pool config should exist");
    assert!(config.probing_enabled);

    let provider = sample_provider(json!({
        "pool_advanced": {
            "probing_enabled": true,
            "probing_interval_minutes": 0,
        }
    }));
    let config = provider_pool_config(&provider).expect("pool config should exist");
    assert!(config.probing_enabled);
}

#[test]
fn parses_zero_sticky_session_ttl_to_disable_sticky_sessions() {
    let config = provider_pool_config_from_config_value(Some(&json!({
        "pool_advanced": {
            "sticky_session_ttl_seconds": 0
        }
    })))
    .expect("pool config should parse");

    assert_eq!(config.sticky_session_ttl_seconds, 0);
}

#[test]
fn parses_zero_cooldown_seconds_to_disable_error_cooldowns() {
    let config = provider_pool_config_from_config_value(Some(&json!({
        "pool_advanced": {
            "rate_limit_cooldown_seconds": 0,
            "overload_cooldown_seconds": 0
        }
    })))
    .expect("pool config should parse");

    assert_eq!(config.rate_limit_cooldown_seconds, 0);
    assert_eq!(config.overload_cooldown_seconds, 0);
}

#[test]
fn parses_legacy_pool_score_weights_from_pool_advanced() {
    let config = provider_pool_config_from_config_value(Some(&json!({
        "pool_advanced": {
            "scoring_weights": {
                "manual_priority": 0,
                "health": 2,
                "probe": 1,
                "quota_remaining": 0,
                "latency": 0,
                "cost_remaining": 1
            }
        }
    })))
    .expect("pool config should parse");

    assert_eq!(config.score_rules.weights.health, 0.5);
    assert_eq!(config.score_rules.weights.probe_freshness, 0.25);
    assert_eq!(config.score_rules.weights.cost_lru, 0.25);
}

#[test]
fn parses_pool_config_from_generic_config_value() {
    let config = provider_pool_config_from_config_value(Some(&json!({
        "pool_advanced": {
            "scheduling_presets": [{"preset": "lru", "enabled": true}],
            "cost_limit_per_key_tokens": 4096
        }
    })))
    .expect("pool config should parse");

    assert!(config.lru_enabled);
    assert_eq!(config.scheduling_presets.len(), 1);
    assert_eq!(config.scheduling_presets[0].preset, "lru");
    assert_eq!(config.cost_limit_per_key_tokens, Some(4096));
}

#[test]
fn defaults_empty_pool_advanced_to_cache_affinity_preset() {
    let config = provider_pool_config_from_config_value(Some(&json!({
        "pool_advanced": {}
    })))
    .expect("pool config should parse");

    assert!(!config.lru_enabled);
    assert_eq!(config.scheduling_presets.len(), 1);
    assert_eq!(config.scheduling_presets[0].preset, "cache_affinity");
    assert!(config.scheduling_presets[0].enabled);
}

#[test]
fn parses_object_style_scheduling_presets_with_modes() {
    let config = provider_pool_config_from_config_value(Some(&json!({
        "pool_advanced": {
            "scheduling_presets": [
                {"preset": "cache_affinity", "enabled": false},
                {"preset": "plus_first", "enabled": true, "mode": "plus_only"},
                {"preset": "pro_first", "enabled": true, "mode": "pro_only"}
            ]
        }
    })))
    .expect("pool config should parse");

    assert!(!config.lru_enabled);
    assert_eq!(config.scheduling_presets.len(), 3);
    assert_eq!(config.scheduling_presets[0].preset, "cache_affinity");
    assert!(!config.scheduling_presets[0].enabled);
    assert_eq!(config.scheduling_presets[1].preset, "plus_first");
    assert_eq!(
        config.scheduling_presets[1].mode.as_deref(),
        Some("plus_only")
    );
    assert_eq!(config.scheduling_presets[2].preset, "pro_first");
    assert_eq!(
        config.scheduling_presets[2].mode.as_deref(),
        Some("pro_only")
    );
}

#[test]
fn parses_legacy_string_style_scheduling_presets() {
    let config = provider_pool_config_from_config_value(Some(&json!({
        "pool_advanced": {
            "lru_enabled": false,
            "scheduling_presets": [
                "free_first",
                "recent_refresh",
                "free_first"
            ]
        }
    })))
    .expect("pool config should parse");

    assert!(!config.lru_enabled);
    assert_eq!(config.scheduling_presets.len(), 3);
    assert_eq!(config.scheduling_presets[0].preset, "lru");
    assert!(!config.scheduling_presets[0].enabled);
    assert_eq!(config.scheduling_presets[1].preset, "free_first");
    assert_eq!(config.scheduling_presets[2].preset, "recent_refresh");
}

#[test]
fn legacy_free_team_first_preset_is_preserved() {
    let config = provider_pool_config_from_config_value(Some(&json!({
        "pool_advanced": {
            "scheduling_presets": [
                {"preset": "free_team_first", "enabled": true, "mode": "team_only"}
            ]
        }
    })))
    .expect("pool config should parse");

    assert_eq!(config.scheduling_presets.len(), 1);
    assert_eq!(config.scheduling_presets[0].preset, "free_team_first");
    assert_eq!(
        config.scheduling_presets[0].mode.as_deref(),
        Some("team_only")
    );
}

#[test]
fn parses_unschedulable_rules_from_pool_advanced() {
    let config = provider_pool_config_from_config_value(Some(&json!({
        "pool_advanced": {
            "unschedulable_rules": [
                {"keyword": "suspended", "duration_minutes": 15},
                {"keyword": "review_required"}
            ]
        }
    })))
    .expect("pool config should parse");

    assert_eq!(config.unschedulable_rules.len(), 2);
    assert_eq!(config.unschedulable_rules[0].keyword, "suspended");
    assert_eq!(config.unschedulable_rules[0].duration_minutes, 15);
    assert_eq!(config.unschedulable_rules[1].keyword, "review_required");
    assert_eq!(config.unschedulable_rules[1].duration_minutes, 5);
}

#[test]
fn cache_affinity_enabled_only_when_it_is_distribution_mode() {
    let cache_affinity = provider_pool_config_from_config_value(Some(&json!({
        "pool_advanced": {
            "scheduling_presets": [
                {"preset": "cache_affinity", "enabled": true},
                {"preset": "priority_first", "enabled": true}
            ]
        }
    })))
    .expect("pool config should parse");
    assert!(provider_pool_cache_affinity_enabled(&cache_affinity));

    let load_balance = provider_pool_config_from_config_value(Some(&json!({
        "pool_advanced": {
            "scheduling_presets": [
                {"preset": "load_balance", "enabled": true},
                {"preset": "cache_affinity", "enabled": true}
            ]
        }
    })))
    .expect("pool config should parse");
    assert!(!provider_pool_cache_affinity_enabled(&load_balance));
}
