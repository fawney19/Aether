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

    let item = build_background_task_list_item(&run);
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
