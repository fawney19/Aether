use super::{dashboard_format_token_compact, dashboard_uses_site_data};

#[test]
fn personal_dashboard_only_narrows_the_role_default() {
    assert!(dashboard_uses_site_data("admin", None));
    assert!(dashboard_uses_site_data("admin", Some("preset=today")));
    assert!(!dashboard_uses_site_data(
        "admin",
        Some("preset=today&scope=personal")
    ));
    for role in ["user", "audit_admin"] {
        assert!(!dashboard_uses_site_data(role, None));
        assert!(!dashboard_uses_site_data(role, Some("scope=admin")));
    }
}

#[test]
fn dashboard_format_token_compact_promotes_above_millions() {
    assert_eq!(dashboard_format_token_compact(999), "999");
    assert_eq!(dashboard_format_token_compact(1_250), "1.25K");
    assert_eq!(dashboard_format_token_compact(12_500_000), "12.5M");
    assert_eq!(dashboard_format_token_compact(1_250_000_000), "1.25B");
    assert_eq!(dashboard_format_token_compact(12_500_000_000_000), "12.5T");
}
