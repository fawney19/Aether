use super::{database_bounded_auth_load_limit, AppState};
use crate::data::{GatewayDataConfig, GatewayDataState};
use aether_data_runtime::repository::candidates::InMemoryRequestCandidateRepository;
use aether_data_runtime::{DatabaseDriver, SqlDatabaseConfig, SqlPoolConfig};
use std::sync::Arc;

#[test]
fn auth_load_gate_reserves_half_of_foreground_database_pool() {
    assert_eq!(
        database_bounded_auth_load_limit(Some(192), Some(92)),
        Some(46)
    );
    assert_eq!(database_bounded_auth_load_limit(Some(4), Some(92)), Some(4));
    assert_eq!(database_bounded_auth_load_limit(Some(64), Some(1)), Some(1));
    assert_eq!(database_bounded_auth_load_limit(None, Some(92)), None);
    assert_eq!(database_bounded_auth_load_limit(Some(64), None), Some(64));
}

#[tokio::test]
async fn runtime_pool_can_disable_background_isolation() {
    let config = GatewayDataConfig::from_database_config(
        SqlDatabaseConfig::new(
            DatabaseDriver::Postgres,
            "postgres://localhost/aether",
            SqlPoolConfig {
                min_connections: 4,
                max_connections: 20,
                ..SqlPoolConfig::default()
            },
        )
        .expect("database config should be valid"),
    );

    let state = AppState::new()
        .expect("app state should build")
        .with_data_config_and_background_isolation(config, false)
        .expect("data state should build");

    assert!(!state.background_data_isolated);
}

#[test]
fn background_worker_state_uses_isolated_data_pool() {
    let mut state = AppState::new().expect("app state should build");
    let foreground = Arc::new(GatewayDataState::disabled());
    let background = Arc::new(GatewayDataState::disabled());
    state.replace_data_states(foreground, background.clone(), true);

    let worker_state = state.background_worker_state();

    assert!(Arc::ptr_eq(&worker_state.data, &state.background_data));
    assert!(!Arc::ptr_eq(&worker_state.data, &state.data));
    assert!(worker_state.data.has_usage_worker_queue());
    assert!(state.background_data_isolated);
}

#[test]
fn request_candidate_queue_writer_uses_background_data_only_when_isolated() {
    let foreground_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let background_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    let foreground = Arc::new(
        GatewayDataState::with_request_candidate_repository_for_tests(foreground_repository),
    );
    let background = Arc::new(
        GatewayDataState::with_request_candidate_repository_for_tests(background_repository),
    );
    let mut state = AppState::new().expect("app state should build");

    state.replace_data_states(foreground, background, true);

    let selected = state.request_candidate_queue_data_state();
    assert!(Arc::ptr_eq(selected, &state.background_data));
    assert!(!Arc::ptr_eq(selected, &state.data));
    let selected_writer = selected
        .request_candidate_writer()
        .expect("isolated background writer should exist");
    let background_writer = state
        .background_data
        .request_candidate_writer()
        .expect("background writer should exist");
    let foreground_writer = state
        .data
        .request_candidate_writer()
        .expect("foreground writer should exist");
    assert!(Arc::ptr_eq(&selected_writer, &background_writer));
    assert!(!Arc::ptr_eq(&selected_writer, &foreground_writer));

    let shared_repository = Arc::new(InMemoryRequestCandidateRepository::default());
    state.replace_data_state(Arc::new(
        GatewayDataState::with_request_candidate_repository_for_tests(shared_repository),
    ));

    let selected = state.request_candidate_queue_data_state();
    assert!(Arc::ptr_eq(selected, &state.data));
    assert!(!state.background_data_isolated);
    let selected_writer = selected
        .request_candidate_writer()
        .expect("shared writer should exist");
    let foreground_writer = state
        .data
        .request_candidate_writer()
        .expect("shared foreground writer should exist");
    assert!(Arc::ptr_eq(&selected_writer, &foreground_writer));
}

#[test]
fn usage_lifecycle_writes_use_background_data_only_when_isolated() {
    let foreground = Arc::new(GatewayDataState::disabled());
    let background = Arc::new(GatewayDataState::disabled());
    let mut state = AppState::new().expect("app state should build");

    state.replace_data_states(foreground, background, true);

    let selected = state.usage_lifecycle_data_state();
    assert!(Arc::ptr_eq(selected, &state.background_data));
    assert!(!Arc::ptr_eq(selected, &state.data));

    state.replace_data_state(Arc::new(GatewayDataState::disabled()));

    let selected = state.usage_lifecycle_data_state();
    assert!(Arc::ptr_eq(selected, &state.data));
    assert!(!state.background_data_isolated);
}

#[test]
fn replacing_shared_data_state_preserves_background_usage_queue() {
    let mut state = AppState::new().expect("app state should build");

    state.replace_data_state(Arc::new(GatewayDataState::disabled()));

    assert!(state.data.has_usage_worker_queue());
    assert!(state.background_data.has_usage_worker_queue());
    assert!(state
        .background_worker_state()
        .data
        .has_usage_worker_queue());
}
