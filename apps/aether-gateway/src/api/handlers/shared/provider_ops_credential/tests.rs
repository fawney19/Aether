use super::{
    canonicalize_provider_ops_base_url, provider_ops_outbound_policy_digest,
    resolve_provider_ops_same_origin_url,
};

#[test]
fn canonical_destination_normalizes_and_enforces_origin() {
    let destination = canonicalize_provider_ops_base_url(" HTTPS://Example.COM:443/api/ ")
        .expect("base URL should normalize");
    assert_eq!(destination.base_url(), "https://example.com/api");
    assert_eq!(destination.origin(), "https://example.com");
    assert!(resolve_provider_ops_same_origin_url(&destination, "/v1/me").is_ok());
    assert!(
        resolve_provider_ops_same_origin_url(&destination, "https://example.com/v1/me").is_ok()
    );
    assert!(resolve_provider_ops_same_origin_url(&destination, "https://evil.test/v1/me").is_err());
    assert!(resolve_provider_ops_same_origin_url(&destination, "//evil.test/v1/me").is_err());
}

#[test]
fn policy_digest_is_independent_of_json_object_order() {
    let destination = canonicalize_provider_ops_base_url("https://example.com")
        .expect("base URL should normalize");
    let left = serde_json::json!({"b": 2, "a": 1});
    let right = serde_json::json!({"a": 1, "b": 2});
    assert_eq!(
        provider_ops_outbound_policy_digest(
            "generic_api",
            "api_key",
            &destination,
            Some(&left),
            None,
        ),
        provider_ops_outbound_policy_digest(
            "generic_api",
            "api_key",
            &destination,
            Some(&right),
            None,
        )
    );
}
