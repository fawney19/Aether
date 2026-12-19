use std::sync::Arc;

use super::{
    build_worker_boot_run, build_worker_boot_run_id, spawn_record_worker_boot,
    BACKGROUND_TASK_RUN_ID_MAX_BYTES,
};
use crate::{data::GatewayDataState, AppState};
use aether_data_contracts::repository::background_tasks::{
    BackgroundTaskKind, BackgroundTaskListQuery, BackgroundTaskReadRepository, BackgroundTaskStatus,
};
use aether_data_runtime::repository::background_tasks::InMemoryBackgroundTaskRepository;

#[test]
fn worker_boot_run_id_is_keyed_only_by_task() {
    assert_eq!(
        build_worker_boot_run_id("usage.queue.worker"),
        "boot:usage.queue.worker"
    );
}

#[test]
fn worker_boot_run_id_preserves_exact_database_limit() {
    let task_key = "t".repeat(BACKGROUND_TASK_RUN_ID_MAX_BYTES - "boot:".len());
    let run_id = build_worker_boot_run_id(&task_key);

    assert_eq!(run_id.len(), BACKGROUND_TASK_RUN_ID_MAX_BYTES);
    assert_eq!(run_id, format!("boot:{task_key}"));
}

#[test]
fn worker_boot_run_id_compacts_oversized_values_deterministically() {
    let task_key = "worker-task-".repeat(8);
    let first = build_worker_boot_run_id(&task_key);
    let second = build_worker_boot_run_id(&task_key);

    assert!(first.len() <= BACKGROUND_TASK_RUN_ID_MAX_BYTES);
    assert_eq!(first, second);
    assert!(first.starts_with("boot:worker-task-"));
    assert!(first.contains('~'));
}

#[test]
fn worker_boot_run_id_hash_distinguishes_shared_long_prefixes() {
    let shared_prefix = "worker-task-with-a-very-long-shared-prefix-".repeat(2);
    let first = build_worker_boot_run_id(&format!("{shared_prefix}a"));
    let second = build_worker_boot_run_id(&format!("{shared_prefix}b"));

    assert_ne!(first, second);
}

#[test]
fn worker_boot_run_id_handles_unicode_at_truncation_boundary() {
    let run_id = build_worker_boot_run_id(&"后台任务".repeat(16));

    assert!(run_id.len() <= BACKGROUND_TASK_RUN_ID_MAX_BYTES);
    assert!(run_id.is_char_boundary(run_id.len()));
    assert!(run_id.starts_with("boot:后台任务"));
}

#[test]
fn worker_boot_run_is_a_gateway_neutral_logical_registration() {
    let run = build_worker_boot_run(
        "usage.queue.worker",
        BackgroundTaskKind::Daemon,
        "daemon",
        123,
    );

    assert_eq!(run.id, "boot:usage.queue.worker");
    assert_eq!(run.status, BackgroundTaskStatus::Running);
    assert_eq!(run.owner_instance, None);
    assert_eq!(run.progress_message.as_deref(), Some("worker registered"));
    assert_eq!(run.created_at_unix_secs, 123);
    assert_eq!(run.started_at_unix_secs, Some(123));
    assert_eq!(run.updated_at_unix_secs, 123);
}

#[tokio::test]
async fn worker_boot_registration_is_shared_without_instance_identifiers() {
    let repository = Arc::new(InMemoryBackgroundTaskRepository::default());
    let state_for = |gateway_instance_id: &str| {
        AppState::new()
            .expect("gateway state should build")
            .with_data_state_for_tests(
                GatewayDataState::disabled()
                    .with_background_task_repository_for_tests(repository.clone()),
            )
            .with_tunnel_identity_for_tests(gateway_instance_id, None)
    };

    spawn_record_worker_boot(
        state_for("gateway-a"),
        "usage.queue.worker",
        BackgroundTaskKind::Daemon,
        "daemon",
    )
    .await
    .expect("gateway-a worker boot recorder should finish");
    spawn_record_worker_boot(
        state_for("gateway-b"),
        "usage.queue.worker",
        BackgroundTaskKind::Daemon,
        "daemon",
    )
    .await
    .expect("gateway-b worker boot recorder should finish");

    let page = repository
        .list_runs(&BackgroundTaskListQuery {
            task_key_substring: Some("usage.queue.worker".to_string()),
            kind: None,
            status: None,
            trigger: None,
            offset: 0,
            limit: 10,
        })
        .await
        .expect("worker boot runs should load");
    assert_eq!(page.total, 1);
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, "boot:usage.queue.worker");
    assert_eq!(page.items[0].owner_instance, None);

    let events = repository
        .list_events("boot:usage.queue.worker", 0, 10, true)
        .await
        .expect("worker boot events should load");
    assert_eq!(events.len(), 2);
    assert!(events.iter().all(|event| event.event_type == "worker_boot"));
    assert!(events.iter().all(|event| event.payload_json.is_none()));
}
