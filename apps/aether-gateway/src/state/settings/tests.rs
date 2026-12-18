use super::AppState;
use crate::data::GatewayDataState;
use crate::infrastructure::cache::SchedulerAffinityTarget;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn system_config_reads_use_short_lived_cache_until_app_invalidation() {
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled()
                .with_system_config_values_for_tests([("site_name".to_string(), json!("old"))]),
        );

    assert_eq!(
        state
            .read_system_config_json_value("site_name")
            .await
            .expect("system config read should succeed"),
        Some(json!("old"))
    );

    state
        .data
        .upsert_system_config_value("site_name", &json!("bypassed"), None)
        .await
        .expect("direct data write should succeed");

    assert_eq!(
        state
            .read_system_config_json_value("site_name")
            .await
            .expect("cached system config read should succeed"),
        Some(json!("old"))
    );

    state
        .upsert_system_config_json_value("site_name", &json!("fresh"), None)
        .await
        .expect("app system config write should succeed");

    assert_eq!(
        state
            .read_system_config_json_value("site_name")
            .await
            .expect("refreshed system config read should succeed"),
        Some(json!("fresh"))
    );
}

#[tokio::test]
async fn stale_system_config_reads_return_before_background_refresh_finishes() {
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled()
                .with_system_config_values_for_tests([("site_name".to_string(), json!("old"))]),
        );
    let fresh_ttl = Duration::from_millis(2);
    let max_staleness = Duration::from_millis(500);

    assert_eq!(
            state
                .read_system_config_json_value_with_cache_windows(
                    "site_name",
                    fresh_ttl,
                    max_staleness,
                )
                .await
                .expect("initial system config read should succeed"),
            Some(json!("old"))
        );
    state
        .data
        .upsert_system_config_value("site_name", &json!("new"), None)
        .await
        .expect("direct data write should succeed");
    tokio::time::sleep(Duration::from_millis(10)).await;

    let started = std::time::Instant::now();
    let stale = state
        .read_system_config_json_value_with_cache_windows("site_name", fresh_ttl, max_staleness)
        .await
        .expect("stale system config read should succeed");
    assert_eq!(stale, Some(json!("old")));
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "stale reads must not wait on refresh"
    );

    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if state
                .system_config_cache
                .get_with_age("site_name", max_staleness)
                .map(|(value, _)| value)
                == Some(Some(json!("new")))
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("background refresh should eventually publish the new value");
}

#[tokio::test]
async fn system_config_reads_reload_synchronously_after_hard_staleness() {
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled()
                .with_system_config_values_for_tests([("site_name".to_string(), json!("old"))]),
        );
    let fresh_ttl = Duration::from_millis(2);
    let max_staleness = Duration::from_millis(10);

    assert_eq!(
            state
                .read_system_config_json_value_with_cache_windows(
                    "site_name",
                    fresh_ttl,
                    max_staleness,
                )
                .await
                .expect("initial system config read should succeed"),
            Some(json!("old"))
        );
    state
        .data
        .upsert_system_config_value("site_name", &json!("new"), None)
        .await
        .expect("direct data write should succeed");
    tokio::time::sleep(Duration::from_millis(25)).await;

    assert_eq!(
            state
                .read_system_config_json_value_with_cache_windows(
                    "site_name",
                    fresh_ttl,
                    max_staleness,
                )
                .await
                .expect("hard-stale system config read should succeed"),
            Some(json!("new"))
        );
}

#[tokio::test]
async fn system_config_entry_write_refreshes_cache_and_scheduler_affinity_for_format_conversion() {
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled().with_system_config_values_for_tests([(
                "enable_format_conversion".to_string(),
                json!(false),
            )]),
        );
    let cache_key = "scheduler_affinity:api-key-1:openai:chat:gpt-5";
    let ttl = std::time::Duration::from_secs(300);

    assert_eq!(
        state
            .read_system_config_json_value("enable_format_conversion")
            .await
            .expect("system config read should succeed"),
        Some(json!(false))
    );
    state.remember_scheduler_affinity_target(
        cache_key,
        SchedulerAffinityTarget {
            provider_id: "provider-old".to_string(),
            endpoint_id: "endpoint-old".to_string(),
            key_id: "key-old".to_string(),
        },
        ttl,
        128,
    );
    assert!(state
        .read_scheduler_affinity_target(cache_key, ttl)
        .is_some());

    let initial_epoch = state.scheduler_affinity_epoch();
    state
        .upsert_system_config_entry("enable_format_conversion", &json!(true), None)
        .await
        .expect("admin config write should succeed");

    assert_eq!(
        state
            .read_system_config_json_value("enable_format_conversion")
            .await
            .expect("system config read should use refreshed cache"),
        Some(json!(true))
    );
    assert!(state.scheduler_affinity_epoch() > initial_epoch);
    assert_eq!(state.read_scheduler_affinity_target(cache_key, ttl), None);
}

#[tokio::test]
async fn system_config_write_refreshes_frontdoor_rpm_default_cache() {
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled().with_system_config_values_for_tests([(
                "rate_limit_per_minute".to_string(),
                json!(1),
            )]),
        );

    assert_eq!(
        state
            .frontdoor_user_rpm()
            .current_system_default_limit(&state)
            .await
            .expect("default rpm limit should read"),
        1
    );
    state
        .upsert_system_config_entry("rate_limit_per_minute", &json!(0), None)
        .await
        .expect("rpm system config should update");

    assert_eq!(
        state
            .frontdoor_user_rpm()
            .current_system_default_limit(&state)
            .await
            .expect("default rpm limit should use refreshed value"),
        0
    );
}

#[tokio::test]
async fn replacing_data_state_clears_system_config_cache() {
    let mut state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled()
                .with_system_config_values_for_tests([("site_name".to_string(), json!("old"))]),
        );

    assert_eq!(
        state
            .read_system_config_json_value("site_name")
            .await
            .expect("system config read should succeed"),
        Some(json!("old"))
    );

    state.replace_data_state(Arc::new(
        GatewayDataState::disabled()
            .with_system_config_values_for_tests([("site_name".to_string(), json!("new"))]),
    ));

    assert_eq!(
        state
            .read_system_config_json_value("site_name")
            .await
            .expect("system config read should reflect replaced data"),
        Some(json!("new"))
    );
}
