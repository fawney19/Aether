use super::*;
use aether_runtime_state::{MemoryRuntimeStateConfig, RuntimeState};

#[test]
fn provider_pool_in_flight_mode_defaults_local_and_allows_runtime_or_off() {
    assert_eq!(
        parse_provider_pool_in_flight_mode(None),
        ProviderPoolInFlightMode::Local
    );
    assert_eq!(
        parse_provider_pool_in_flight_mode(Some("")),
        ProviderPoolInFlightMode::Local
    );
    assert_eq!(
        parse_provider_pool_in_flight_mode(Some("runtime")),
        ProviderPoolInFlightMode::Runtime
    );
    assert_eq!(
        parse_provider_pool_in_flight_mode(Some("redis")),
        ProviderPoolInFlightMode::Runtime
    );
    assert_eq!(
        parse_provider_pool_in_flight_mode(Some("off")),
        ProviderPoolInFlightMode::Off
    );
    assert_eq!(
        parse_provider_pool_in_flight_mode(Some("0")),
        ProviderPoolInFlightMode::Off
    );
}

#[tokio::test]
async fn in_flight_guard_tracks_and_releases_provider_tokens() {
    let runtime = Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let provider_id = "provider-guard-release";
    let guard = acquire_provider_pool_in_flight_guard(
        runtime.clone(),
        provider_id,
        "request-1",
        Some("candidate-1"),
        "key-1",
    )
    .await
    .expect("guard should be acquired");

    assert_eq!(
        provider_pool_live_in_flight_count(runtime.as_ref(), provider_id).await,
        1
    );

    guard.release().await;

    assert_eq!(
        provider_pool_live_in_flight_count(runtime.as_ref(), provider_id).await,
        0
    );
}

#[tokio::test]
async fn provider_key_limit_rejects_concurrent_guard_until_release() {
    let runtime = Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let first = acquire_provider_pool_in_flight_guard_with_key_limit(
        runtime.clone(),
        "provider-limit",
        "request-1",
        Some("candidate-1"),
        "key-limit",
        Some(1),
    )
    .await
    .expect("first admission should resolve")
    .expect("first guard should be acquired");

    let second = acquire_provider_pool_in_flight_guard_with_key_limit(
        runtime.clone(),
        "provider-limit",
        "request-2",
        Some("candidate-2"),
        "key-limit",
        Some(1),
    )
    .await;
    assert!(matches!(
        second,
        Err(RuntimeSemaphoreError::Saturated { limit: 1, .. })
    ));

    first.release().await;
    let replacement = acquire_provider_pool_in_flight_guard_with_key_limit(
        runtime,
        "provider-limit",
        "request-3",
        Some("candidate-3"),
        "key-limit",
        Some(1),
    )
    .await
    .expect("replacement admission should resolve")
    .expect("replacement guard should acquire after release");
    drop(replacement);
}

#[tokio::test]
async fn demand_snapshot_uses_instant_in_flight_for_fast_rise_and_ema_for_fall() {
    let runtime = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let provider_id = "provider-demand-snapshot";
    let mut guards = Vec::new();
    for idx in 0..10 {
        let guard = acquire_provider_pool_in_flight_guard(
            Arc::new(runtime.clone()),
            provider_id,
            "request-1",
            Some(&format!("candidate-{idx}")),
            "key-1",
        )
        .await
        .expect("guard");
        guards.push(guard);
    }

    let high = sample_provider_pool_demand(&runtime, provider_id, 100, 50).await;
    assert_eq!(high.in_flight, 10);
    assert_eq!(high.desired_hot, 12);

    drop(guards);
    let low = sample_provider_pool_demand(&runtime, provider_id, 100, 50).await;
    assert_eq!(low.in_flight, 0);
    assert!(low.ema_in_flight > 0.0);
    assert!(low.desired_hot >= PROVIDER_POOL_DEMAND_FLOOR);
    assert!(low.desired_hot < high.desired_hot);
}

#[test]
fn desired_hot_without_provider_limit_is_capped_by_active_keys() {
    assert_eq!(provider_pool_desired_hot(100, 100.0, 37, usize::MAX), 37);
}
