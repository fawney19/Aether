use super::sanitize_admin_audit_metadata;
use serde_json::json;

#[test]
fn admin_audit_metadata_drops_credentials_and_url_components() {
    let metadata = sanitize_admin_audit_metadata(Some(&json!({
        "category": "security",
        "authorization": "Bearer audit-secret",
        "nested": {
            "refresh_token": "refresh-secret",
            "endpoint_url": "https://user:password@example.test/v1?token=query-secret#fragment",
            "safe_count": 2
        }
    })));

    assert_eq!(metadata["category"], "security");
    assert!(metadata.get("authorization").is_none());
    assert!(metadata["nested"].get("refresh_token").is_none());
    assert_eq!(
        metadata["nested"]["endpoint_url"],
        "https://example.test/v1"
    );
    assert_eq!(metadata["nested"]["safe_count"], 2);
    let encoded = metadata.to_string();
    for secret in ["audit-secret", "refresh-secret", "password", "query-secret"] {
        assert!(!encoded.contains(secret), "leaked {secret}");
    }
}
