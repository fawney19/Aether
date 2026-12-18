use super::{
    error_body_indicates_quota_exhaustion, parse_google_quota_cooldown_seconds_at,
    provider_pool_key_terminal_error_reason, record_provider_pool_error,
    record_provider_pool_stream_timeout, record_provider_pool_success,
    resolve_transient_cooldown_ttl,
};
use crate::state::read_admin_provider_pool_runtime_state;
use crate::{
    provider_pool_quota_probe_active_members_key, ProviderPoolConfig, ProviderPoolSchedulingPreset,
    ProviderPoolUnschedulableRule,
};
use aether_runtime_state::{RedisClientConfig, RuntimeState, RuntimeStateConfig};
use aether_testing_support::ManagedRedisServer;
use std::collections::BTreeMap;

async fn start_managed_redis_or_skip() -> Option<ManagedRedisServer> {
    match ManagedRedisServer::start().await {
        Ok(server) => Some(server),
        Err(err) if err.to_string().contains("No such file or directory") => {
            eprintln!("skipping redis-backed pool runtime test: {err}");
            None
        }
        Err(err) => panic!("redis server should start: {err}"),
    }
}

fn sample_pool_config() -> ProviderPoolConfig {
    ProviderPoolConfig {
        scheduling_presets: vec![
            ProviderPoolSchedulingPreset {
                preset: "cache_affinity".to_string(),
                enabled: true,
                mode: None,
            },
            ProviderPoolSchedulingPreset {
                preset: "latency_first".to_string(),
                enabled: true,
                mode: None,
            },
        ],
        unschedulable_rules: Vec::new(),
        lru_enabled: true,
        skip_exhausted_accounts: false,
        reserve_minimum_quota: false,
        sticky_session_ttl_seconds: 120,
        latency_window_seconds: 600,
        latency_sample_limit: 10,
        cost_window_seconds: 600,
        cost_limit_per_key_tokens: Some(10_000),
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
        score_rules: aether_scheduling_pool::PoolMemberScoreRules::default(),
        stream_timeout_threshold: 3,
        stream_timeout_window_seconds: 1800,
        stream_timeout_cooldown_seconds: 300,
    }
}

async fn build_runtime(redis_url: &str, key_prefix: &str) -> RuntimeState {
    RuntimeState::from_config(RuntimeStateConfig::redis(RedisClientConfig {
        url: redis_url.to_string(),
        key_prefix: Some(key_prefix.to_string()),
    }))
    .await
    .expect("runtime state should build")
}

async fn wait_for_active_probe_members_empty(runtime: &RuntimeState, set_key: &str) {
    for _ in 0..20 {
        let members = runtime
            .set_members(set_key)
            .await
            .expect("active members should read");
        if members.is_empty() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let members = runtime
        .set_members(set_key)
        .await
        .expect("active members should read");
    assert!(members.is_empty());
}

#[test]
fn parses_google_quota_cooldown_from_reset_timestamp() {
    let now_unix_secs = chrono::DateTime::parse_from_rfc3339("2026-04-17T10:00:00Z")
        .expect("timestamp should parse")
        .timestamp()
        .max(0) as u64;
    let cooldown = parse_google_quota_cooldown_seconds_at(
        Some(
            r#"{
                    "error": {
                        "message": "Quota exhausted.",
                        "details": [{
                            "metadata": {
                                "quotaResetTimeStamp": "2026-04-17T10:01:30Z"
                            }
                        }]
                    }
                }"#,
        ),
        now_unix_secs,
    );

    assert_eq!(cooldown, Some(90));
}

#[test]
fn parses_google_quota_cooldown_from_reset_delay_and_message() {
    let now_unix_secs = chrono::DateTime::parse_from_rfc3339("2026-04-17T10:00:00Z")
        .expect("timestamp should parse")
        .timestamp()
        .max(0) as u64;
    let delay_cooldown = parse_google_quota_cooldown_seconds_at(
        Some(
            r#"{
                    "error": {
                        "message": "Quota exhausted.",
                        "details": [{
                            "metadata": {
                                "quotaResetDelay": "1h30m15s"
                            }
                        }]
                    }
                }"#,
        ),
        now_unix_secs,
    );
    let message_cooldown = parse_google_quota_cooldown_seconds_at(
        Some(
            r#"{
                    "error": {
                        "message": "Too many requests, reset after 45m."
                    }
                }"#,
        ),
        now_unix_secs,
    );

    assert_eq!(delay_cooldown, Some(5_415));
    assert_eq!(message_cooldown, Some(2_700));
}

#[test]
fn terminal_error_reason_detects_workspace_deactivated_errors() {
    assert_eq!(
        provider_pool_key_terminal_error_reason(
            402,
            Some(r#"{"error":{"message":"workspace has been deactivated"}}"#),
        )
        .as_deref(),
        Some("workspace_deactivated_402:workspace has been deactivated")
    );
    assert_eq!(
        provider_pool_key_terminal_error_reason(
            400,
            Some(r#"{"error":{"message":"deactivated_workspace"}}"#),
        )
        .as_deref(),
        Some("workspace_deactivated_400:deactivated_workspace")
    );
}

#[test]
fn terminal_error_reason_detects_account_ban_errors() {
    assert_eq!(
        provider_pool_key_terminal_error_reason(
            403,
            Some(r#"{"error":{"message":"AccountSuspendedException: account suspended"}}"#),
        )
        .as_deref(),
        Some("forbidden_403")
    );
    assert_eq!(
        provider_pool_key_terminal_error_reason(
            423,
            Some(r#"{"error":{"message":"account access denied"}}"#),
        )
        .as_deref(),
        Some("account_locked_423")
    );
}

#[test]
fn zero_cooldown_settings_disable_retry_after_transient_cooldowns() {
    let mut pool_config = sample_pool_config();
    pool_config.rate_limit_cooldown_seconds = 0;
    pool_config.overload_cooldown_seconds = 0;

    assert_eq!(
        resolve_transient_cooldown_ttl(429, Some(120), &pool_config),
        0
    );
    assert_eq!(
        resolve_transient_cooldown_ttl(503, Some(120), &pool_config),
        0
    );
    assert_eq!(resolve_transient_cooldown_ttl(500, None, &pool_config), 0);
}

#[test]
fn detects_quota_exhaustion_markers_in_429_bodies() {
    assert!(error_body_indicates_quota_exhaustion(Some(
        r#"{"error":{"status":"RESOURCE_EXHAUSTED","message":"quota exceeded"}}"#,
    )));
    assert!(!error_body_indicates_quota_exhaustion(Some(
        r#"{"error":{"message":"temporary rate limit"}}"#,
    )));
}

#[tokio::test]
async fn success_feedback_writes_sticky_lru_cost_and_latency() {
    let Some(redis) = start_managed_redis_or_skip().await else {
        return;
    };
    let state = build_runtime(redis.redis_url(), "pool_runtime_success_feedback").await;
    let runtime = &state;
    let pool_config = sample_pool_config();
    let key_ids = vec!["key-1".to_string()];

    record_provider_pool_success(
        runtime,
        "provider-1",
        "key-1",
        &pool_config,
        Some("session-1"),
        120,
        Some(80),
    )
    .await;

    let runtime = read_admin_provider_pool_runtime_state(
        runtime,
        "provider-1",
        &key_ids,
        &pool_config,
        Some("session-1"),
    )
    .await;

    assert_eq!(runtime.total_sticky_sessions, 1);
    assert_eq!(
        runtime.scheduling.sticky_bound_key_id.as_deref(),
        Some("key-1")
    );
    assert_eq!(runtime.sticky_sessions_by_key.get("key-1"), Some(&1));
    assert_eq!(
        runtime.scheduling.cost_window_usage_by_key.get("key-1"),
        Some(&120)
    );
    assert_eq!(
        runtime.scheduling.latency_avg_ms_by_key.get("key-1"),
        Some(&80.0)
    );
    assert!(runtime.scheduling.lru_score_by_key.contains_key("key-1"));
}

#[tokio::test]
async fn success_feedback_does_not_write_sticky_when_ttl_is_zero() {
    let Some(redis) = start_managed_redis_or_skip().await else {
        return;
    };
    let state = build_runtime(redis.redis_url(), "pool_runtime_no_sticky_without_affinity").await;
    let runtime = &state;
    let mut pool_config = sample_pool_config();
    pool_config.sticky_session_ttl_seconds = 0;
    let key_ids = vec!["key-1".to_string()];

    record_provider_pool_success(
        runtime,
        "provider-1",
        "key-1",
        &pool_config,
        Some("session-1"),
        120,
        Some(80),
    )
    .await;

    let runtime = read_admin_provider_pool_runtime_state(
        runtime,
        "provider-1",
        &key_ids,
        &pool_config,
        Some("session-1"),
    )
    .await;

    assert_eq!(runtime.total_sticky_sessions, 0);
    assert_eq!(runtime.scheduling.sticky_bound_key_id, None);
    assert_eq!(runtime.sticky_sessions_by_key.get("key-1"), None);
    assert_eq!(
        runtime.scheduling.cost_window_usage_by_key.get("key-1"),
        Some(&120)
    );
    assert!(runtime.scheduling.lru_score_by_key.contains_key("key-1"));
}

#[tokio::test]
async fn success_feedback_does_not_write_sticky_without_cache_affinity() {
    let Some(redis) = start_managed_redis_or_skip().await else {
        return;
    };
    let state = build_runtime(redis.redis_url(), "pool_runtime_no_sticky_load_balance").await;
    let runtime = &state;
    let mut pool_config = sample_pool_config();
    pool_config.scheduling_presets = vec![ProviderPoolSchedulingPreset {
        preset: "load_balance".to_string(),
        enabled: true,
        mode: None,
    }];
    pool_config.lru_enabled = false;
    let key_ids = vec!["key-1".to_string()];

    record_provider_pool_success(
        runtime,
        "provider-1",
        "key-1",
        &pool_config,
        Some("session-1"),
        120,
        Some(80),
    )
    .await;

    let runtime = read_admin_provider_pool_runtime_state(
        runtime,
        "provider-1",
        &key_ids,
        &pool_config,
        Some("session-1"),
    )
    .await;

    assert_eq!(runtime.total_sticky_sessions, 0);
    assert_eq!(runtime.scheduling.sticky_bound_key_id, None);
    assert_eq!(runtime.sticky_sessions_by_key.get("key-1"), None);
    assert_eq!(
        runtime.scheduling.cost_window_usage_by_key.get("key-1"),
        Some(&120)
    );
    assert_eq!(
        runtime.scheduling.latency_avg_ms_by_key.get("key-1"),
        Some(&80.0)
    );
    assert!(runtime.scheduling.lru_score_by_key.contains_key("key-1"));
}

#[tokio::test]
async fn error_feedback_respects_retry_after_for_rate_limits() {
    let Some(redis) = start_managed_redis_or_skip().await else {
        return;
    };
    let state = build_runtime(redis.redis_url(), "pool_runtime_error_feedback").await;
    let runtime = &state;
    let pool_config = sample_pool_config();
    let key_ids = vec!["key-2".to_string()];

    record_provider_pool_error(
        runtime,
        "provider-1",
        "key-2",
        &pool_config,
        429,
        Some(r#"{"error":{"message":"rate limited"}}"#),
        Some(&BTreeMap::from([(
            "Retry-After".to_string(),
            "120".to_string(),
        )])),
    )
    .await;

    let runtime =
        read_admin_provider_pool_runtime_state(runtime, "provider-1", &key_ids, &pool_config, None)
            .await;

    assert_eq!(
        runtime
            .scheduling
            .cooldown_reason_by_key
            .get("key-2")
            .map(String::as_str),
        Some("rate_limited_429")
    );
    assert!(runtime
        .cooldown_ttl_by_key
        .get("key-2")
        .is_some_and(|ttl| *ttl <= 120 && *ttl >= 100));
}

#[tokio::test]
async fn error_feedback_does_not_write_cooldown_when_429_or_529_cooldown_is_zero() {
    let Some(redis) = start_managed_redis_or_skip().await else {
        return;
    };
    let state = build_runtime(redis.redis_url(), "pool_runtime_zero_cooldown").await;
    let runtime = &state;
    let mut pool_config = sample_pool_config();
    pool_config.rate_limit_cooldown_seconds = 0;
    pool_config.overload_cooldown_seconds = 0;
    let key_ids = vec!["key-429".to_string(), "key-529".to_string()];

    record_provider_pool_error(
        runtime,
        "provider-1",
        "key-429",
        &pool_config,
        429,
        Some(r#"{"error":{"message":"rate limited"}}"#),
        Some(&BTreeMap::from([(
            "Retry-After".to_string(),
            "120".to_string(),
        )])),
    )
    .await;
    record_provider_pool_error(
        runtime,
        "provider-1",
        "key-529",
        &pool_config,
        529,
        Some(r#"{"error":{"message":"overloaded"}}"#),
        None,
    )
    .await;

    let runtime =
        read_admin_provider_pool_runtime_state(runtime, "provider-1", &key_ids, &pool_config, None)
            .await;

    assert!(runtime.scheduling.cooldown_reason_by_key.is_empty());
    assert!(runtime.cooldown_ttl_by_key.is_empty());
}

#[tokio::test]
async fn error_feedback_removes_active_probe_member_when_key_becomes_unschedulable() {
    let Some(redis) = start_managed_redis_or_skip().await else {
        return;
    };
    let state = build_runtime(redis.redis_url(), "pool_runtime_evict_active_probe").await;
    let runtime = &state;
    let pool_config = sample_pool_config();
    let set_key = provider_pool_quota_probe_active_members_key("provider-1");
    runtime
        .set_add(&set_key, "key-2")
        .await
        .expect("active member should insert");

    record_provider_pool_error(
        runtime,
        "provider-1",
        "key-2",
        &pool_config,
        429,
        Some(r#"{"error":{"message":"rate limited"}}"#),
        None,
    )
    .await;

    wait_for_active_probe_members_empty(runtime, &set_key).await;

    runtime
        .set_add(&set_key, "key-402")
        .await
        .expect("active member should insert");
    record_provider_pool_error(
        runtime,
        "provider-1",
        "key-402",
        &pool_config,
        402,
        Some(r#"{"error":{"message":"quota exhausted"}}"#),
        None,
    )
    .await;
    wait_for_active_probe_members_empty(runtime, &set_key).await;
}

#[tokio::test]
async fn error_feedback_uses_google_quota_cooldown_when_retry_after_missing() {
    let Some(redis) = start_managed_redis_or_skip().await else {
        return;
    };
    let state = build_runtime(redis.redis_url(), "pool_runtime_google_quota_cooldown").await;
    let runtime = &state;
    let pool_config = sample_pool_config();
    let key_ids = vec!["key-google-429".to_string()];

    record_provider_pool_error(
        runtime,
        "provider-1",
        "key-google-429",
        &pool_config,
        429,
        Some(
            r#"{
                    "error": {
                        "message": "Quota exhausted. reset after 45s.",
                        "status": "RESOURCE_EXHAUSTED",
                        "details": [{
                            "metadata": {
                                "quotaResetDelay": "45s"
                            }
                        }]
                    }
                }"#,
        ),
        None,
    )
    .await;

    let runtime =
        read_admin_provider_pool_runtime_state(runtime, "provider-1", &key_ids, &pool_config, None)
            .await;

    assert_eq!(
        runtime
            .scheduling
            .cooldown_reason_by_key
            .get("key-google-429")
            .map(String::as_str),
        Some("quota_exhausted_429")
    );
    assert!(runtime
        .cooldown_ttl_by_key
        .get("key-google-429")
        .is_some_and(|ttl| *ttl <= 45 && *ttl >= 30));
}

#[tokio::test]
async fn error_feedback_caps_long_retry_after_cooldowns_at_32_minutes() {
    let Some(redis) = start_managed_redis_or_skip().await else {
        return;
    };
    let state = build_runtime(redis.redis_url(), "pool_runtime_capped_cooldown").await;
    let runtime = &state;
    let pool_config = sample_pool_config();
    let key_ids = vec!["key-long-cooldown".to_string()];

    record_provider_pool_error(
        runtime,
        "provider-1",
        "key-long-cooldown",
        &pool_config,
        429,
        Some(r#"{"error":{"message":"rate limited"}}"#),
        Some(&BTreeMap::from([(
            "Retry-After".to_string(),
            "3600".to_string(),
        )])),
    )
    .await;

    let runtime =
        read_admin_provider_pool_runtime_state(runtime, "provider-1", &key_ids, &pool_config, None)
            .await;

    assert_eq!(
        runtime
            .scheduling
            .cooldown_reason_by_key
            .get("key-long-cooldown")
            .map(String::as_str),
        Some("rate_limited_429")
    );
    assert!(runtime
        .cooldown_ttl_by_key
        .get("key-long-cooldown")
        .is_some_and(|ttl| *ttl <= 32 * 60 && *ttl >= 31 * 60));
}

#[tokio::test]
async fn severe_account_errors_do_not_use_pool_cooldown() {
    let Some(redis) = start_managed_redis_or_skip().await else {
        return;
    };
    let state = build_runtime(redis.redis_url(), "pool_runtime_circuit_no_cooldown").await;
    let runtime = &state;
    let pool_config = sample_pool_config();
    let key_ids = vec!["key-account-disabled".to_string()];

    assert_eq!(
        provider_pool_key_terminal_error_reason(
            401,
            Some(r#"{"error":{"message":"account has been deactivated"}}"#),
        )
        .as_deref(),
        Some("account_deactivated_401")
    );
    record_provider_pool_error(
        runtime,
        "provider-1",
        "key-account-disabled",
        &pool_config,
        401,
        Some(r#"{"error":{"message":"account has been deactivated"}}"#),
        None,
    )
    .await;

    let runtime =
        read_admin_provider_pool_runtime_state(runtime, "provider-1", &key_ids, &pool_config, None)
            .await;

    assert!(!runtime
        .scheduling
        .cooldown_reason_by_key
        .contains_key("key-account-disabled"));
    assert!(!runtime
        .cooldown_ttl_by_key
        .contains_key("key-account-disabled"));
}

#[tokio::test]
async fn error_feedback_applies_unschedulable_rule_cooldown() {
    let Some(redis) = start_managed_redis_or_skip().await else {
        return;
    };
    let state = build_runtime(redis.redis_url(), "pool_runtime_unschedulable_rule").await;
    let runtime = &state;
    let mut pool_config = sample_pool_config();
    pool_config.unschedulable_rules = vec![ProviderPoolUnschedulableRule {
        keyword: "review required".to_string(),
        duration_minutes: 7,
    }];
    let key_ids = vec!["key-3".to_string()];

    record_provider_pool_error(
        runtime,
        "provider-1",
        "key-3",
        &pool_config,
        418,
        Some(r#"{"error":{"message":"manual review required before reuse"}}"#),
        None,
    )
    .await;

    let runtime =
        read_admin_provider_pool_runtime_state(runtime, "provider-1", &key_ids, &pool_config, None)
            .await;

    assert_eq!(
        runtime
            .scheduling
            .cooldown_reason_by_key
            .get("key-3")
            .map(String::as_str),
        Some("rule:review required")
    );
    assert!(runtime
        .cooldown_ttl_by_key
        .get("key-3")
        .is_some_and(|ttl| *ttl <= 420 && *ttl >= 380));
}

#[tokio::test]
async fn error_feedback_ignores_client_bad_request_for_cooldown() {
    let Some(redis) = start_managed_redis_or_skip().await else {
        return;
    };
    let state = build_runtime(redis.redis_url(), "pool_runtime_ignore_400").await;
    let runtime = &state;
    let mut pool_config = sample_pool_config();
    pool_config.unschedulable_rules = vec![ProviderPoolUnschedulableRule {
        keyword: "review required".to_string(),
        duration_minutes: 7,
    }];
    let key_ids = vec!["key-client-400".to_string()];

    record_provider_pool_error(
        runtime,
        "provider-1",
        "key-client-400",
        &pool_config,
        400,
        Some(r#"{"error":{"message":"manual review required before reuse"}}"#),
        None,
    )
    .await;

    let runtime =
        read_admin_provider_pool_runtime_state(runtime, "provider-1", &key_ids, &pool_config, None)
            .await;

    assert!(!runtime
        .scheduling
        .cooldown_reason_by_key
        .contains_key("key-client-400"));
    assert!(!runtime.cooldown_ttl_by_key.contains_key("key-client-400"));
}

#[tokio::test]
async fn stream_timeout_policy_cools_down_after_threshold() {
    let Some(redis) = start_managed_redis_or_skip().await else {
        return;
    };
    let state = build_runtime(redis.redis_url(), "pool_runtime_stream_timeout").await;
    let runtime_state = &state;
    let mut pool_config = sample_pool_config();
    pool_config.stream_timeout_threshold = 2;
    pool_config.stream_timeout_window_seconds = 300;
    pool_config.stream_timeout_cooldown_seconds = 90;
    let key_ids = vec!["key-4".to_string()];

    record_provider_pool_stream_timeout(runtime_state, "provider-1", "key-4", &pool_config).await;
    record_provider_pool_stream_timeout(runtime_state, "provider-1", "key-4", &pool_config).await;

    let mut runtime = read_admin_provider_pool_runtime_state(
        runtime_state,
        "provider-1",
        &key_ids,
        &pool_config,
        None,
    )
    .await;
    for _ in 0..20 {
        if runtime
            .scheduling
            .cooldown_reason_by_key
            .get("key-4")
            .map(String::as_str)
            == Some("stream_timeout_x2")
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        runtime = read_admin_provider_pool_runtime_state(
            runtime_state,
            "provider-1",
            &key_ids,
            &pool_config,
            None,
        )
        .await;
    }

    assert_eq!(
        runtime
            .scheduling
            .cooldown_reason_by_key
            .get("key-4")
            .map(String::as_str),
        Some("stream_timeout_x2")
    );
    assert!(runtime
        .cooldown_ttl_by_key
        .get("key-4")
        .is_some_and(|ttl| *ttl <= 90 && *ttl >= 70));
}
