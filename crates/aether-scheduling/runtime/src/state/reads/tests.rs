use super::super::keys::{pool_cooldown_key, pool_cost_key, pool_latency_key, pool_sticky_key};
use super::{
    bounded_runtime_window_metric_key_ids, current_unix_secs,
    read_admin_provider_pool_runtime_state, read_provider_pool_scheduling_runtime_state,
    read_provider_pool_sticky_bound_key_id,
};
use crate::provider_pool_config_from_config_value;
use crate::ProviderPoolConfig;
use aether_runtime_state::{MemoryRuntimeStateConfig, RedisClientConfig, RuntimeState};
use aether_testing_support::ManagedRedisServer;
use serde_json::json;
use std::time::Duration;

fn config(value: serde_json::Value) -> ProviderPoolConfig {
    provider_pool_config_from_config_value(Some(&json!({ "pool_advanced": value })))
        .expect("pool config")
}

#[tokio::test]
async fn probe_snapshot_counts_the_entire_set_but_only_materializes_scheduling_hits() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let pool_config = config(json!({"probing_enabled": true}));
    let key = super::provider_pool_quota_probe_active_members_key("p");
    for i in 0..1024 {
        runtime.set_add(&key, &format!("k-{i}")).await.unwrap();
    }
    let page = ["k-7", "missing", "k-7", "k-44"].map(String::from);
    let mut scheduled =
        read_provider_pool_scheduling_runtime_state(&runtime, "p", &page, &pool_config, None).await;
    assert_eq!(scheduled.active_probe_count(), 1024);
    assert_eq!(
        scheduled.active_probe_member_ids,
        std::collections::BTreeSet::from(["k-7".to_owned(), "k-44".to_owned()])
    );
    scheduled.active_probe_member_ids.remove("k-7");
    assert_eq!(scheduled.active_probe_count(), 1023);

    let admin =
        read_admin_provider_pool_runtime_state(&runtime, "p", &page, &pool_config, None).await;
    assert_eq!(admin.active_probe_count(), 1024);
    assert_eq!(admin.active_probe_member_ids.len(), 1024);
    assert_eq!(admin.active_probe_off_page, 0);
}

async fn seed_window_metrics(runtime: &RuntimeState, provider_id: &str, key_id: &str) {
    let now = current_unix_secs() as f64;
    for (key, member, timestamp) in [
        (pool_cost_key(provider_id, key_id), "current:70", now),
        (pool_cost_key(provider_id, key_id), "earlier:30", now - 1.0),
        (
            pool_cost_key(provider_id, key_id),
            "expired:999",
            now - 20_000.0,
        ),
        (pool_latency_key(provider_id, key_id), "first:10", now),
        (
            pool_latency_key(provider_id, key_id),
            "second:30",
            now - 1.0,
        ),
    ] {
        runtime
            .score_set(&key, member, timestamp)
            .await
            .expect("seed window");
    }
}

async fn admin_command_count(runtime: &RuntimeState) -> u64 {
    runtime
        .redis_diagnostics()
        .await
        .expect("diagnostics")
        .expect("Redis runtime")
        .lanes
        .into_iter()
        .find(|lane| lane.lane == "admin")
        .expect("admin lane")
        .command_count
}

#[tokio::test]
async fn scheduling_runtime_aggregates_bounded_windows_and_falls_back_for_large_windows() {
    let redis = match ManagedRedisServer::start().await {
        Ok(server) => server,
        Err(err) if err.to_string().contains("No such file or directory") => {
            eprintln!("skipping redis-backed scheduling runtime test: {err}");
            return;
        }
        Err(err) => panic!("start Redis: {err}"),
    };
    let runtime = RuntimeState::redis(
        RedisClientConfig {
            url: redis.redis_url().to_string(),
            key_prefix: Some("pool-window-aggregation-test".to_string()),
        },
        Some(1_000),
    )
    .await
    .expect("runtime Redis");
    let keys = vec!["bounded".to_string(), "large".to_string()];
    let now = current_unix_secs() as f64;
    for (key_id, count) in [(&keys[0], 512), (&keys[1], 2048)] {
        let cost_key = pool_cost_key("pool", key_id);
        for index in 0..count {
            runtime
                .score_set(&cost_key, &format!("{index}:100"), now)
                .await
                .expect("seed cost window");
        }
        runtime
            .score_set(&cost_key, "expired:9999999", now - 20_000.0)
            .await
            .expect("expired cost");
        for (member, score) in [("first:10", now), ("second:30", now), ("zero:0", now)] {
            runtime
                .score_set(&pool_latency_key("pool", key_id), member, score)
                .await
                .expect("seed latency");
        }
    }
    let pool_config = config(json!({
        "cost_limit_per_key_tokens": 50_000,
        "cost_window_seconds": 600,
        "latency_window_seconds": 600,
        "scheduling_presets": [{"preset": "latency_first", "enabled": true}]
    }));
    let scheduled =
        read_provider_pool_scheduling_runtime_state(&runtime, "pool", &keys, &pool_config, None)
            .await;
    assert_eq!(
        scheduled.scheduling.cost_window_usage_by_key.get("bounded"),
        Some(&51_200)
    );
    assert_eq!(
        scheduled.scheduling.cost_window_usage_by_key.get("large"),
        Some(&204_800)
    );
    assert_eq!(
        scheduled.scheduling.latency_avg_ms_by_key.get("bounded"),
        Some(&20.0)
    );
    assert_eq!(
        scheduled.scheduling.latency_avg_ms_by_key.get("large"),
        Some(&20.0)
    );

    runtime
        .score_remove_by_score(&pool_cost_key("pool", "large"), f64::INFINITY)
        .await
        .expect("reset window");
    runtime
        .score_set(&pool_cost_key("pool", "large"), "after-reset:75", now)
        .await
        .expect("post-reset cost");
    let reset =
        read_provider_pool_scheduling_runtime_state(&runtime, "pool", &keys, &pool_config, None)
            .await;
    assert_eq!(
        reset.scheduling.cost_window_usage_by_key.get("large"),
        Some(&75)
    );

    runtime
        .kv_set(&pool_cost_key("pool", "large"), "wrong-type", None)
        .await
        .expect("simulate invalid metric key");
    let partial =
        read_provider_pool_scheduling_runtime_state(&runtime, "pool", &keys, &pool_config, None)
            .await;
    assert_eq!(
        partial.scheduling.cost_window_usage_by_key.get("bounded"),
        Some(&51_200),
        "one failed aggregate must not discard another key's strict cost check"
    );
}

#[tokio::test]
async fn scheduling_runtime_skips_admin_scan_and_unused_window_queries() {
    let redis = match ManagedRedisServer::start().await {
        Ok(server) => server,
        Err(err) if err.to_string().contains("No such file or directory") => {
            eprintln!("skipping redis-backed scheduling runtime test: {err}");
            return;
        }
        Err(err) => panic!("Redis server should start: {err}"),
    };
    let runtime = RuntimeState::redis(
        RedisClientConfig {
            url: redis.redis_url().to_string(),
            key_prefix: Some("scheduling-runtime-reads".to_string()),
        },
        Some(2_000),
    )
    .await
    .expect("Redis runtime");
    let pool_config = config(json!({}));
    let keys = vec!["ready".to_string(), "cooling".to_string()];
    seed_window_metrics(&runtime, "pool", "ready").await;
    for session in ["current", "other"] {
        runtime
            .kv_set(
                &pool_sticky_key("pool", session),
                "ready".to_string(),
                Some(Duration::from_secs(60)),
            )
            .await
            .expect("seed sticky session");
    }
    runtime
        .kv_set(
            &pool_cooldown_key("pool", "cooling"),
            "rate_limit".to_string(),
            Some(Duration::from_secs(60)),
        )
        .await
        .expect("seed cooldown");

    let before = admin_command_count(&runtime).await;
    let scheduled = read_provider_pool_scheduling_runtime_state(
        &runtime,
        "pool",
        &keys,
        &pool_config,
        Some("current"),
    )
    .await;
    let after = admin_command_count(&runtime).await;

    assert_eq!(
        after - before,
        1,
        "only the diagnostics INFO may use the admin lane"
    );
    assert_eq!(
        scheduled.scheduling.sticky_bound_key_id.as_deref(),
        Some("ready")
    );
    assert_eq!(
        scheduled
            .scheduling
            .cooldown_reason_by_key
            .get("cooling")
            .map(String::as_str),
        Some("rate_limit")
    );
    assert!(scheduled.cooldown_ttl_by_key.is_empty());
    assert!(scheduled.scheduling.cost_window_usage_by_key.is_empty());
    assert!(scheduled.scheduling.latency_avg_ms_by_key.is_empty());
    assert_eq!(scheduled.total_sticky_sessions, 0);

    let admin = read_admin_provider_pool_runtime_state(
        &runtime,
        "pool",
        &keys,
        &pool_config,
        Some("current"),
    )
    .await;
    assert_eq!(admin.total_sticky_sessions, 2);
    assert_eq!(admin.sticky_sessions_by_key.get("ready"), Some(&2));
    assert_eq!(
        admin.scheduling.cost_window_usage_by_key.get("ready"),
        Some(&100)
    );
    assert_eq!(
        admin.scheduling.latency_avg_ms_by_key.get("ready"),
        Some(&20.0)
    );
    assert!(admin
        .cooldown_ttl_by_key
        .get("cooling")
        .is_some_and(|ttl| *ttl > 0));
}

#[tokio::test]
async fn scheduling_runtime_loads_only_metrics_used_by_enabled_strategies() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let keys = vec!["key".to_string()];
    seed_window_metrics(&runtime, "pool", "key").await;
    for (value, expected_cost, expected_latency) in [
        (json!({}), false, false),
        (json!({"cost_limit_per_key_tokens": 100}), true, false),
        (json!({"cost_limit_per_key_tokens": 0}), true, false),
        (
            json!({"scheduling_presets": [{"preset": "cost_first", "enabled": true}]}),
            true,
            false,
        ),
        (
            json!({"scheduling_presets": [{"preset": "quota_balanced", "enabled": true}]}),
            true,
            false,
        ),
        (
            json!({"scheduling_presets": [{"preset": "latency_first", "enabled": true}]}),
            false,
            true,
        ),
        (
            json!({"scheduling_presets": [
                {"preset": "cost_first", "enabled": false},
                {"preset": "latency_first", "enabled": false}
            ]}),
            false,
            false,
        ),
    ] {
        let pool_config = config(value.clone());
        let snapshot = read_provider_pool_scheduling_runtime_state(
            &runtime,
            "pool",
            &keys,
            &pool_config,
            None,
        )
        .await;
        assert_eq!(
            snapshot
                .scheduling
                .cost_window_usage_by_key
                .get("key")
                .copied(),
            expected_cost.then_some(100),
            "config: {value}"
        );
        assert_eq!(
            snapshot
                .scheduling
                .latency_avg_ms_by_key
                .get("key")
                .copied(),
            expected_latency.then_some(20.0),
            "config: {value}"
        );
    }
}

#[tokio::test]
async fn scheduling_runtime_checks_cost_for_candidates_beyond_admin_display_limit() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let keys = (0..513)
        .map(|index| format!("key-{index}"))
        .collect::<Vec<_>>();
    seed_window_metrics(&runtime, "pool", &keys[512]).await;
    let pool_config = config(json!({ "cost_limit_per_key_tokens": 100 }));
    let snapshot =
        read_provider_pool_scheduling_runtime_state(&runtime, "pool", &keys, &pool_config, None)
            .await;
    assert_eq!(
        snapshot.scheduling.cost_window_usage_by_key.get(&keys[512]),
        Some(&100)
    );
}

#[tokio::test]
async fn scheduling_sticky_lookup_invalidates_a_cooled_down_binding() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let pool_config = config(json!({}));
    let sticky_key = pool_sticky_key("pool", "session");
    runtime
        .kv_set(&sticky_key, "key".to_string(), None)
        .await
        .expect("sticky session");
    runtime
        .kv_set(
            &pool_cooldown_key("pool", "key"),
            "rate_limit".to_string(),
            None,
        )
        .await
        .expect("cooldown");
    assert!(read_provider_pool_sticky_bound_key_id(
        &runtime,
        "pool",
        &pool_config,
        Some("session")
    )
    .await
    .is_none());
    assert!(!runtime
        .kv_exists(&sticky_key)
        .await
        .expect("sticky existence"));
}

#[test]
fn runtime_window_metric_key_ids_are_bounded() {
    let key_ids = vec![
        "key-1".to_string(),
        "key-2".to_string(),
        "key-3".to_string(),
    ];

    let bounded = bounded_runtime_window_metric_key_ids(&key_ids, 2);

    assert_eq!(bounded, &key_ids[..2]);
}

#[test]
fn runtime_window_metric_key_ids_keep_at_least_one_key() {
    let key_ids = vec!["key-1".to_string(), "key-2".to_string()];

    let bounded = bounded_runtime_window_metric_key_ids(&key_ids, 0);

    assert_eq!(bounded, &key_ids[..1]);
}
