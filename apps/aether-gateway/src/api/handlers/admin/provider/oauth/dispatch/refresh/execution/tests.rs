#[test]
fn manual_refresh_uses_fenced_state_persistence_without_redundant_clear() {
    let source = include_str!("../execution.rs");
    assert!(source.contains("persist_local_oauth_refresh_failure_state"));
    let redundant_clear = ["clear_provider_catalog_key_", "oauth_invalid_marker"].concat();
    let unfenced_persistence = ["persist_provider_quota_", "refresh_state"].concat();
    assert!(!source.contains(&redundant_clear));
    assert!(!source.contains(&unfenced_persistence));
}
