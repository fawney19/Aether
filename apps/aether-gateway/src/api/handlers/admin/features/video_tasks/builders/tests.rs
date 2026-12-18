use super::{admin_video_task_error_projection, build_admin_video_task_list_item};
use aether_data_contracts::repository::video_tasks::{StoredVideoTask, VideoTaskStatus};
use std::collections::BTreeMap;

fn failed_task() -> StoredVideoTask {
    StoredVideoTask::new(
        "task-1".to_string(),
        None,
        "request-1".to_string(),
        Some("user-1".to_string()),
        None,
        Some("alice".to_string()),
        None,
        None,
        Some("provider-1".to_string()),
        Some("endpoint-1".to_string()),
        Some("key-1".to_string()),
        Some("openai:video".to_string()),
        Some("openai:video".to_string()),
        false,
        Some("video-model".to_string()),
        None,
        None,
        None,
        None,
        None,
        None,
        VideoTaskStatus::Failed,
        100,
        None,
        0,
        10,
        None,
        1,
        10,
        1,
        None,
        Some(2),
        2,
        Some("authentication_error".to_string()),
        Some("Authorization: Bearer live-secret at https://api.example?key=secret".to_string()),
        None,
        None,
    )
    .expect("task")
}

#[test]
fn video_task_payload_does_not_return_historical_raw_error_text() {
    let task = failed_task();
    assert_eq!(
        admin_video_task_error_projection(&task).as_deref(),
        Some("authentication_error")
    );
    let payload = build_admin_video_task_list_item(&task, &BTreeMap::new());
    assert_eq!(payload["error_message"], "authentication_error");
    assert!(!payload.to_string().contains("live-secret"));
}
