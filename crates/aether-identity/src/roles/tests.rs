use super::{can_access_admin_console, can_write_admin_console, normalize_assignable_user_role};

#[test]
fn audit_admin_can_access_but_not_write_admin_console() {
    assert!(can_access_admin_console("audit_admin"));
    assert!(!can_write_admin_console("audit_admin"));
}

#[test]
fn assignable_roles_include_audit_admin() {
    assert_eq!(
        normalize_assignable_user_role(" audit_admin "),
        Some("audit_admin")
    );
    assert_eq!(normalize_assignable_user_role("admin"), Some("admin"));
    assert_eq!(normalize_assignable_user_role("user"), Some("user"));
    assert_eq!(normalize_assignable_user_role("owner"), None);
}
