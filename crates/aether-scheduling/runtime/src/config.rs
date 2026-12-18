use crate::{ProviderPoolConfig, ProviderPoolSchedulingPreset, ProviderPoolUnschedulableRule};
use aether_scheduling_pool::{PoolMemberScoreRules, PoolMemberScoreWeights};
use serde_json::{Map, Value};

/// The request path only needs the provider limit. Worker timing and global
/// concurrency stay in the background task's configuration.
pub fn pool_probe_max_keys_per_provider() -> usize {
    parse_probe_limit(
        std::env::var("POOL_QUOTA_PROBE_MAX_KEYS_PER_PROVIDER")
            .ok()
            .as_deref(),
    )
}

fn parse_probe_limit(raw: Option<&str>) -> usize {
    raw.and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(usize::MAX)
}

const POOL_ALLOWED_SCHEDULING_PRESETS: &[&str] = &[
    "lru",
    "cache_affinity",
    "load_balance",
    "single_account",
    "priority_first",
    "free_team_first",
    "free_first",
    "team_first",
    "plus_first",
    "pro_first",
    "health_first",
    "latency_first",
    "cost_first",
    "quota_balanced",
    "recent_refresh",
];

fn json_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|raw| u64::try_from(raw).ok()))
}

fn json_f64(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| {
        value
            .as_str()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .and_then(|value| value.parse::<f64>().ok())
    })
}

fn parse_pool_probe_target_percent(pool_advanced: &Map<String, Value>) -> Option<f64> {
    pool_advanced
        .get("probing_target_percent")
        .or_else(|| pool_advanced.get("probing_active_target_percent"))
        .or_else(|| pool_advanced.get("active_probe_target_percent"))
        .and_then(json_f64)
        .filter(|value| value.is_finite() && *value > 0.0)
        .map(|value| value.clamp(0.0, 100.0))
}

fn parse_pool_probe_target_count(pool_advanced: &Map<String, Value>) -> Option<u64> {
    pool_advanced
        .get("probing_target_count")
        .or_else(|| pool_advanced.get("probing_active_target_count"))
        .or_else(|| pool_advanced.get("active_probe_target_count"))
        .and_then(json_u64)
        .filter(|value| *value > 0)
        .map(|value| value.min(100_000))
}

fn pool_score_weight(object: &Map<String, Value>, names: &[&str], current: f64) -> f64 {
    names
        .iter()
        .find_map(|name| {
            object
                .get(*name)
                .and_then(json_f64)
                .filter(|value| value.is_finite() && *value >= 0.0)
        })
        .unwrap_or(current)
}

fn parse_pool_score_weights(
    raw_weights: Option<&Map<String, Value>>,
    current: PoolMemberScoreWeights,
) -> PoolMemberScoreWeights {
    let Some(raw_weights) = raw_weights else {
        return current;
    };
    PoolMemberScoreWeights {
        manual_priority: pool_score_weight(
            raw_weights,
            &["manual_priority", "priority", "internal_priority"],
            current.manual_priority,
        ),
        health: pool_score_weight(raw_weights, &["health"], current.health),
        probe_freshness: pool_score_weight(
            raw_weights,
            &["probe_freshness", "freshness", "probe"],
            current.probe_freshness,
        ),
        quota_remaining: pool_score_weight(
            raw_weights,
            &["quota_remaining", "quota", "quota_available"],
            current.quota_remaining,
        ),
        latency: pool_score_weight(raw_weights, &["latency"], current.latency),
        cost_lru: pool_score_weight(
            raw_weights,
            &["cost_lru", "cost_remaining", "cost", "lru"],
            current.cost_lru,
        ),
    }
}

fn parse_pool_score_rules(pool_advanced: &Map<String, Value>) -> PoolMemberScoreRules {
    let mut rules = PoolMemberScoreRules::default();

    for key in ["score_weights", "pool_score_weights", "scoring_weights"] {
        rules.weights = parse_pool_score_weights(
            pool_advanced.get(key).and_then(Value::as_object),
            rules.weights,
        );
    }

    if let Some(score_rules) = pool_advanced
        .get("score_rules")
        .or_else(|| pool_advanced.get("pool_score_rules"))
        .and_then(Value::as_object)
    {
        rules.weights = parse_pool_score_weights(
            score_rules.get("weights").and_then(Value::as_object),
            rules.weights,
        );
        if let Some(ttl_seconds) = score_rules
            .get("probe_freshness_ttl_seconds")
            .or_else(|| score_rules.get("score_probe_freshness_ttl_seconds"))
            .and_then(json_u64)
            .filter(|value| *value > 0)
        {
            rules.probe_freshness_ttl_seconds = ttl_seconds.min(7 * 24 * 3600);
        }
        if let Some(cap) = score_rules
            .get("unschedulable_score_cap")
            .or_else(|| score_rules.get("hard_state_score_cap"))
            .and_then(json_f64)
            .filter(|value| value.is_finite())
        {
            rules.unschedulable_score_cap = cap.clamp(0.0, 1.0);
        }
        if let Some(penalty) = score_rules
            .get("probe_failure_penalty")
            .and_then(json_f64)
            .filter(|value| value.is_finite())
        {
            rules.probe_failure_penalty = penalty.clamp(0.0, 1.0);
        }
        if let Some(penalty) = score_rules
            .get("request_failure_penalty")
            .or_else(|| score_rules.get("runtime_failure_penalty"))
            .and_then(json_f64)
            .filter(|value| value.is_finite())
        {
            rules.request_failure_penalty = penalty.clamp(0.0, 1.0);
        }
        if let Some(threshold) = score_rules
            .get("probe_failure_cooldown_threshold")
            .or_else(|| score_rules.get("probe_failure_hard_state_threshold"))
            .and_then(json_u64)
        {
            rules.probe_failure_cooldown_threshold = threshold.min(100);
        }
    }

    rules.effective()
}

fn normalize_pool_preset_mode(preset: &str, raw_mode: Option<&Value>) -> Option<String> {
    match preset {
        "cache_affinity" => Some(
            raw_mode
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| matches!(*value, "single_account" | "lru"))
                .unwrap_or("single_account")
                .to_string(),
        ),
        "free_team_first" | "free_first" | "team_first" | "plus_first" | "pro_first" => {
            let default_mode = match preset {
                "free_team_first" => "both",
                "free_first" => "free_only",
                "team_first" => "team_only",
                "plus_first" => "plus_only",
                "pro_first" => "pro_only",
                _ => unreachable!("preset covered by outer match"),
            };
            let normalized = raw_mode
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| value.to_ascii_lowercase())
                .filter(|value| match preset {
                    "free_team_first" => {
                        matches!(value.as_str(), "free_only" | "team_only" | "both")
                    }
                    "free_first" => value == "free_only",
                    "team_first" => value == "team_only",
                    "plus_first" => value == "plus_only",
                    "pro_first" => value == "pro_only",
                    _ => false,
                })
                .unwrap_or_else(|| default_mode.to_string());
            Some(normalized)
        }
        _ => None,
    }
}

fn parse_object_style_pool_scheduling_presets(
    presets: &[Value],
) -> Vec<ProviderPoolSchedulingPreset> {
    let mut normalized = Vec::new();
    let mut seen = std::collections::BTreeSet::new();

    for item in presets {
        let Some(object) = item.as_object() else {
            continue;
        };
        let Some(preset) = object
            .get("preset")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| value.to_ascii_lowercase())
        else {
            continue;
        };
        if !POOL_ALLOWED_SCHEDULING_PRESETS.contains(&preset.as_str())
            || !seen.insert(preset.clone())
        {
            continue;
        }
        normalized.push(ProviderPoolSchedulingPreset {
            mode: normalize_pool_preset_mode(&preset, object.get("mode")),
            preset,
            enabled: object
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        });
    }

    if normalized.is_empty() {
        vec![ProviderPoolSchedulingPreset {
            preset: "lru".to_string(),
            enabled: true,
            mode: None,
        }]
    } else {
        normalized
    }
}

fn parse_legacy_string_style_pool_scheduling_presets(
    raw_pool_advanced: &Map<String, Value>,
    presets: &[Value],
) -> Vec<ProviderPoolSchedulingPreset> {
    let lru_enabled = raw_pool_advanced
        .get("lru_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let mut normalized = vec![ProviderPoolSchedulingPreset {
        preset: "lru".to_string(),
        enabled: lru_enabled,
        mode: None,
    }];
    let mut seen = std::collections::BTreeSet::from(["lru".to_string()]);

    for item in presets {
        let Some(preset) = item
            .as_str()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| value.to_ascii_lowercase())
        else {
            continue;
        };
        if preset == "lru"
            || !POOL_ALLOWED_SCHEDULING_PRESETS.contains(&preset.as_str())
            || !seen.insert(preset.clone())
        {
            continue;
        }
        normalized.push(ProviderPoolSchedulingPreset {
            preset,
            enabled: true,
            mode: None,
        });
    }

    normalized
}

fn parse_pool_scheduling_presets_from_legacy_fields(
    raw_pool_advanced: &Map<String, Value>,
) -> Vec<ProviderPoolSchedulingPreset> {
    if raw_pool_advanced
        .get("lru_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        vec![ProviderPoolSchedulingPreset {
            preset: "lru".to_string(),
            enabled: true,
            mode: None,
        }]
    } else {
        vec![ProviderPoolSchedulingPreset {
            preset: "cache_affinity".to_string(),
            enabled: true,
            mode: None,
        }]
    }
}

fn parse_pool_scheduling_presets(
    raw_pool_advanced: &Map<String, Value>,
) -> Vec<ProviderPoolSchedulingPreset> {
    match raw_pool_advanced
        .get("scheduling_presets")
        .and_then(Value::as_array)
    {
        Some(presets) if !presets.is_empty() => match presets.first() {
            Some(Value::Object(_)) => parse_object_style_pool_scheduling_presets(presets),
            Some(Value::String(_)) => {
                parse_legacy_string_style_pool_scheduling_presets(raw_pool_advanced, presets)
            }
            _ => parse_pool_scheduling_presets_from_legacy_fields(raw_pool_advanced),
        },
        _ => parse_pool_scheduling_presets_from_legacy_fields(raw_pool_advanced),
    }
}

fn parse_pool_unschedulable_rules(
    raw_pool_advanced: &Map<String, Value>,
) -> Vec<ProviderPoolUnschedulableRule> {
    raw_pool_advanced
        .get("unschedulable_rules")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let object = item.as_object()?;
            let keyword = object
                .get("keyword")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())?;
            Some(ProviderPoolUnschedulableRule {
                keyword: keyword.to_string(),
                duration_minutes: object
                    .get("duration_minutes")
                    .and_then(json_u64)
                    .filter(|value| *value > 0)
                    .unwrap_or(5),
            })
        })
        .collect()
}

fn admin_provider_pool_lru_enabled(scheduling_presets: &[ProviderPoolSchedulingPreset]) -> bool {
    scheduling_presets
        .iter()
        .any(|item| item.enabled && item.preset.eq_ignore_ascii_case("lru"))
}

pub fn provider_pool_cache_affinity_enabled(pool_config: &ProviderPoolConfig) -> bool {
    let mut seen = std::collections::BTreeSet::new();
    for item in &pool_config.scheduling_presets {
        let preset = item.preset.trim().to_ascii_lowercase();
        if preset.is_empty() || !seen.insert(preset.clone()) {
            continue;
        }
        if !item.enabled {
            continue;
        }
        if matches!(
            preset.as_str(),
            "lru" | "cache_affinity" | "load_balance" | "single_account"
        ) {
            return preset == "cache_affinity";
        }
    }
    false
}

pub fn provider_pool_config(
    provider: &aether_provider_catalog::repository::StoredProviderCatalogProvider,
) -> Option<ProviderPoolConfig> {
    provider_pool_config_from_config_value(provider.config.as_ref())
}

pub fn provider_pool_config_from_config_value(
    config: Option<&serde_json::Value>,
) -> Option<ProviderPoolConfig> {
    let raw_pool_advanced = config
        .and_then(Value::as_object)
        .and_then(|config| config.get("pool_advanced"))?;

    let Some(pool_advanced) = raw_pool_advanced.as_object() else {
        return Some(ProviderPoolConfig {
            scheduling_presets: vec![ProviderPoolSchedulingPreset {
                preset: "cache_affinity".to_string(),
                enabled: true,
                mode: None,
            }],
            unschedulable_rules: Vec::new(),
            lru_enabled: false,
            skip_exhausted_accounts: true,
            reserve_minimum_quota: false,
            sticky_session_ttl_seconds: 3600,
            latency_window_seconds: 3600,
            latency_sample_limit: 50,
            cost_window_seconds: 18_000,
            cost_limit_per_key_tokens: None,
            rate_limit_cooldown_seconds: 300,
            overload_cooldown_seconds: 30,
            probing_enabled: false,
            probing_target_percent: None,
            probing_target_count: None,
            probe_concurrency: 4,
            account_self_check_enabled: false,
            account_self_check_interval_minutes: 60,
            account_self_check_concurrency: 4,
            score_top_n: 128,
            score_fallback_scan_limit: 4096,
            score_rules: PoolMemberScoreRules::default(),
            stream_timeout_threshold: 3,
            stream_timeout_window_seconds: 1800,
            stream_timeout_cooldown_seconds: 300,
        });
    };

    let scheduling_presets = parse_pool_scheduling_presets(pool_advanced);
    let unschedulable_rules = parse_pool_unschedulable_rules(pool_advanced);
    let score_rules = parse_pool_score_rules(pool_advanced);

    Some(ProviderPoolConfig {
        lru_enabled: admin_provider_pool_lru_enabled(&scheduling_presets),
        scheduling_presets,
        unschedulable_rules,
        skip_exhausted_accounts: pool_advanced
            .get("ignore_exhausted_accounts")
            .and_then(Value::as_bool)
            .map(|ignore| !ignore)
            .unwrap_or(true),
        reserve_minimum_quota: pool_advanced
            .get("reserve_minimum_quota")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        sticky_session_ttl_seconds: pool_advanced
            .get("sticky_session_ttl_seconds")
            .and_then(json_u64)
            .unwrap_or(3600),
        latency_window_seconds: pool_advanced
            .get("latency_window_seconds")
            .and_then(json_u64)
            .filter(|value| *value > 0)
            .unwrap_or(3600),
        latency_sample_limit: pool_advanced
            .get("latency_sample_limit")
            .and_then(json_u64)
            .filter(|value| *value > 0)
            .unwrap_or(50),
        cost_window_seconds: pool_advanced
            .get("cost_window_seconds")
            .and_then(json_u64)
            .filter(|value| *value > 0)
            .unwrap_or(18_000),
        cost_limit_per_key_tokens: pool_advanced
            .get("cost_limit_per_key_tokens")
            .and_then(json_u64),
        rate_limit_cooldown_seconds: pool_advanced
            .get("rate_limit_cooldown_seconds")
            .and_then(json_u64)
            .unwrap_or(300),
        overload_cooldown_seconds: pool_advanced
            .get("overload_cooldown_seconds")
            .and_then(json_u64)
            .unwrap_or(30),
        probing_enabled: pool_advanced
            .get("probing_enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        probing_target_percent: parse_pool_probe_target_percent(pool_advanced),
        probing_target_count: parse_pool_probe_target_count(pool_advanced),
        probe_concurrency: pool_advanced
            .get("probe_concurrency")
            .and_then(json_u64)
            .filter(|value| *value > 0)
            .map(|value| value.min(64))
            .unwrap_or(4),
        account_self_check_enabled: pool_advanced
            .get("account_self_check_enabled")
            .or_else(|| pool_advanced.get("self_check_enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        account_self_check_interval_minutes: pool_advanced
            .get("account_self_check_interval_minutes")
            .or_else(|| pool_advanced.get("self_check_interval_minutes"))
            .and_then(json_u64)
            .filter(|value| *value > 0)
            .map(|value| value.min(1440))
            .unwrap_or(60),
        account_self_check_concurrency: pool_advanced
            .get("account_self_check_concurrency")
            .or_else(|| pool_advanced.get("self_check_concurrency"))
            .and_then(json_u64)
            .filter(|value| *value > 0)
            .map(|value| value.min(64))
            .unwrap_or(4),
        score_top_n: pool_advanced
            .get("score_top_n")
            .and_then(json_u64)
            .filter(|value| *value > 0)
            .map(|value| value.min(4096))
            .unwrap_or(128),
        score_fallback_scan_limit: pool_advanced
            .get("score_fallback_scan_limit")
            .and_then(json_u64)
            .filter(|value| *value > 0)
            .map(|value| value.min(50_000))
            .unwrap_or(4096),
        score_rules,
        stream_timeout_threshold: pool_advanced
            .get("stream_timeout_threshold")
            .and_then(json_u64)
            .filter(|value| *value > 0)
            .unwrap_or(3),
        stream_timeout_window_seconds: pool_advanced
            .get("stream_timeout_window_seconds")
            .and_then(json_u64)
            .filter(|value| *value > 0)
            .unwrap_or(1800),
        stream_timeout_cooldown_seconds: pool_advanced
            .get("stream_timeout_cooldown_seconds")
            .and_then(json_u64)
            .filter(|value| *value > 0)
            .unwrap_or(300),
    })
}

#[cfg(test)]
mod tests;
