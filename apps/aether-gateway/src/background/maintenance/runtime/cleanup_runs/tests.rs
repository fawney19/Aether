use super::{cleanup_data_layer_error_category, parse_cleanup_run_records, AdminCleanupRunRecord};
use aether_data_contracts::DataLayerError;
use serde_json::json;

#[test]
fn cleanup_error_categories_do_not_include_data_layer_details() {
    let error = DataLayerError::Postgres(
        "connection failed for postgresql://admin:database-secret@db.internal/aether".to_string(),
    );

    assert_eq!(cleanup_data_layer_error_category(&error), "postgres");
    assert!(!cleanup_data_layer_error_category(&error).contains("database-secret"));
}

#[test]
fn cleanup_history_read_projection_removes_legacy_error_details() {
    let secret = "postgres error: password=database-secret path=/srv/aether/private.db";
    let stored = AdminCleanupRunRecord {
        id: "cleanup-secret-regression".to_string(),
        kind: "usage_cleanup".to_string(),
        trigger: "manual".to_string(),
        status: "failed".to_string(),
        message: "请求记录手动清理失败".to_string(),
        started_at_unix_secs: 1,
        completed_at_unix_secs: Some(2),
        duration_ms: Some(10),
        summary: json!({}),
        error: Some(secret.to_string()),
    };

    let records = parse_cleanup_run_records(json!([stored]));
    let serialized = serde_json::to_string(&records).expect("cleanup records should serialize");

    assert_eq!(records[0].error.as_deref(), Some("postgres"));
    assert!(!serialized.contains("database-secret"));
    assert!(!serialized.contains("/srv/aether/private.db"));
}
