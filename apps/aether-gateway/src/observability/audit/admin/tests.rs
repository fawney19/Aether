use super::{
    classify_admin_audit_response, sanitize_admin_audit_path, sanitize_admin_audit_target_id,
    AdminAuditLogLevel,
};
use axum::http::{Method, StatusCode};

#[test]
fn classifies_read_not_found_as_info_not_found() {
    assert_eq!(
        classify_admin_audit_response(&Method::GET, StatusCode::NOT_FOUND),
        ("not_found", AdminAuditLogLevel::Info)
    );
}

#[test]
fn classifies_mutation_not_found_as_warn_failed() {
    assert_eq!(
        classify_admin_audit_response(&Method::DELETE, StatusCode::NOT_FOUND),
        ("failed", AdminAuditLogLevel::Warn)
    );
}

#[test]
fn audit_paths_drop_sensitive_query_values() {
    assert_eq!(
        sanitize_admin_audit_path("/api/admin/providers?token=secret&api_key=live-key&limit=25"),
        "/api/admin/providers?limit=25"
    );
    assert_eq!(
        sanitize_admin_audit_path("/install/one-time-secret?view=raw"),
        "/install/[redacted]?view=raw"
    );
}

#[test]
fn path_shaped_audit_targets_drop_sensitive_query_values() {
    assert_eq!(
        sanitize_admin_audit_target_id(
            "/api/admin/monitoring/trace/request-1?token=secret&limit=25".to_string(),
        ),
        "/api/admin/monitoring/trace/request-1?limit=25"
    );
    assert_eq!(
        sanitize_admin_audit_target_id("resource-id?literal".to_string()),
        "resource-id?literal"
    );
}
