use crate::background::task_runtime::{task_definition, TASK_KEY_SYSTEM_S3_BACKUP};

#[test]
fn backup_worker_skips_already_recorded_slot() {
    let slot = "days:2026-05-23T19:00:00Z";

    assert!(super::should_start_scheduled_backup(
        Some("days:2026-05-22T19:00:00Z"),
        slot
    ));
    assert!(!super::should_start_scheduled_backup(Some(slot), slot));
}

#[test]
fn backup_worker_has_distinct_supervisor_task_key() {
    assert_ne!(super::S3_BACKUP_WORKER_TASK_KEY, TASK_KEY_SYSTEM_S3_BACKUP);
    assert!(task_definition(super::S3_BACKUP_WORKER_TASK_KEY).is_some());
}
