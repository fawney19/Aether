use super::build_background_task_list_item;
use aether_data_contracts::repository::background_tasks::{
    BackgroundTaskKind, BackgroundTaskStatus, StoredBackgroundTaskRun,
};
use serde_json::json;

#[test]
fn task_list_item_exposes_only_safe_diagnostic_presence_flags() {
    let run = StoredBackgroundTaskRun {
        id: "run-1".to_string(),
        task_key: "provider.oauth.import".to_string(),
        kind: BackgroundTaskKind::OnDemand,
        trigger: "manual".to_string(),
        status: BackgroundTaskStatus::Failed,
        attempt: 1,
        max_attempts: 3,
        owner_instance: Some("gateway-1".to_string()),
        progress_percent: 100,
        progress_message: Some("task failed".to_string()),
        payload_json: Some(json!({"refresh_token": "secret-refresh-token"})),
        result_json: Some(json!({"access_token": "secret-access-token"})),
        error_message: Some("upstream error containing secret-api-key".to_string()),
        cancel_requested: false,
        created_by: Some("admin".to_string()),
        created_at_unix_secs: 1,
        started_at_unix_secs: Some(2),
        finished_at_unix_secs: Some(3),
        updated_at_unix_secs: 3,
    };

    let item = build_background_task_list_item(&(&run).into());
    assert_eq!(item["status"], "failed");
    assert_eq!(item["has_payload"], true);
    assert_eq!(item["has_result"], true);
    assert_eq!(item["has_error"], true);
    assert!(item.get("payload").is_none());
    assert!(item.get("result").is_none());
    assert!(item.get("error_message").is_none());

    let serialized = item.to_string();
    for secret in [
        "secret-refresh-token",
        "secret-access-token",
        "secret-api-key",
    ] {
        assert!(!serialized.contains(secret));
    }
}

#[test]
fn task_filter_validates_enums_and_limits_offsets_before_repository_reads() {
    let (page, filter) = super::task_list_filter(Some(
        "page=3&page_size=250&kind=daemon&status=running&task_key=cleanup",
    ))
    .unwrap();
    assert_eq!((page, filter.offset, filter.limit), (3, 200, 100));
    assert_eq!(filter.status, Some(BackgroundTaskStatus::Running));
    assert_eq!(filter.kind, Some(BackgroundTaskKind::Daemon));
    assert_eq!(filter.task_key_substring.as_deref(), Some("cleanup"));
    for invalid in [
        "kind=bad",
        "status=bad",
        "page=not-a-number",
        "page_size=-2",
        "page=18446744073709551615",
    ] {
        let err = super::task_list_filter(Some(invalid)).unwrap_err();
        assert_eq!(
            super::task_bad_request(err).status(),
            axum::http::StatusCode::BAD_REQUEST
        );
    }
}

#[test]
fn task_ids_decode_once_across_list_actions_without_crossing_a_path_boundary() {
    for suffix in ["", "/events", "/cancel", "/trigger"] {
        for id in ["boot:video.task.poller", "boot%3Avideo.task.poller"] {
            let path = format!("/api/admin/tasks/{id}{suffix}");
            assert_eq!(
                super::task_path_segment(&path, suffix).as_deref(),
                Some("boot:video.task.poller")
            );
        }
        for id in ["", "a/b", "a%2Fb", "%5C", "%2E%2E", "%00", "%FF"] {
            let path = format!("/api/admin/tasks/{id}{suffix}");
            assert!(super::task_path_segment(&path, suffix).is_none());
        }
    }
    assert!(super::task_path_segment("/api/admin/tasks/%73tats", "").is_none());
    assert_eq!(
        super::task_path_segment("/api/admin/tasks/keep%253A", "").as_deref(),
        Some("keep%3A")
    );
}
