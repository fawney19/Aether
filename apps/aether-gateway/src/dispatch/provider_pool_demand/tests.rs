use super::*;
use aether_runtime_state::{MemoryRuntimeStateConfig, RuntimeState};
use aether_scheduling_runtime::demand::{
    acquire_provider_pool_in_flight_guard, provider_pool_live_in_flight_count,
};
use std::sync::Arc;

#[test]
fn execution_observation_deduplicates_websocket_attempts_by_logical_turn() {
    let context = serde_json::json!({"websocket_logical_turn_id": "logical-turn-1"});
    assert_eq!(
        execution_observation_request_id("attempt-1", Some(&context)),
        execution_observation_request_id("attempt-2", Some(&context)),
    );
    assert_ne!(
        execution_observation_request_id("logical-turn-1", None),
        execution_observation_request_id("attempt-1", Some(&context)),
    );
    assert_eq!(
        execution_observation_request_id("http-request", None),
        "http-request"
    );
    assert_eq!(
        execution_observation_request_id(
            "http-request",
            Some(&serde_json::json!({"websocket_logical_turn_id": " "}))
        ),
        "http-request",
    );
}

#[tokio::test]
async fn execution_activity_survives_disabled_pool_tracking_and_clears_on_release_or_drop() {
    let activity = Arc::new(crate::observability::execution_activity::ExecutionActivity::default());
    // Pool mode Off (without a key limit) returns None. Execution admission
    // still attaches the independent observation to a disabled wrapper.
    let mut guard = ProviderPoolInFlightGuard::observe_execution(
        None,
        activity.begin(
            "request-1",
            "provider-1",
            Some("Provider"),
            Some("client-model"),
        ),
    );
    let snapshot = activity.snapshot();
    assert_eq!(snapshot["providers"][0]["current_concurrency"], 1);
    assert_eq!(snapshot["providers"][0]["requests_per_minute"], 1);
    assert_eq!(snapshot["models"][0]["model"], "client-model");
    guard.release_inner().await;
    assert_eq!(
        activity.snapshot()["providers"][0]["current_concurrency"],
        0
    );
    assert!(guard.observed_activity.is_none());
    drop(guard);

    let guard = ProviderPoolInFlightGuard::observe_execution(
        None,
        activity.begin(
            "request-2",
            "provider-1",
            Some("Provider"),
            Some("client-model"),
        ),
    );
    assert_eq!(activity.snapshot()["models"][0]["current_concurrency"], 1);
    drop(guard);
    let snapshot = activity.snapshot();
    assert_eq!(snapshot["models"][0]["current_concurrency"], 0);
    assert_eq!(snapshot["providers"][0]["requests_per_minute"], 2);
}

#[tokio::test]
async fn execution_activity_releases_with_an_existing_pool_guard() {
    let runtime = Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
    let activity = Arc::new(crate::observability::execution_activity::ExecutionActivity::default());
    let provider_id = "provider-observed-release";
    let pool_guard = acquire_provider_pool_in_flight_guard(
        runtime.clone(),
        provider_id,
        "request-1",
        Some("candidate-1"),
        "key-1",
    )
    .await
    .expect("pool guard should be acquired");
    let guard = ProviderPoolInFlightGuard::observe_execution(
        Some(ProviderPoolInFlightGuard {
            observed_activity: None,
            permit: Some(pool_guard),
        }),
        activity.begin("request-1", provider_id, Some("Provider"), None),
    );
    assert_eq!(
        provider_pool_live_in_flight_count(runtime.as_ref(), provider_id).await,
        1
    );
    assert_eq!(
        activity.snapshot()["providers"][0]["current_concurrency"],
        1
    );
    guard.release().await;
    assert_eq!(
        provider_pool_live_in_flight_count(runtime.as_ref(), provider_id).await,
        0
    );
    assert_eq!(
        activity.snapshot()["providers"][0]["current_concurrency"],
        0
    );
}
