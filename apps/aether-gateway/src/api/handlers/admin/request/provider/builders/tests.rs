use serde_json::json;

use super::validate_admin_endpoint_stream_policy;

#[test]
fn search_endpoint_rejects_explicit_streaming_policy_for_all_config_keys() {
    for (api_format, key, value) in [
        (
            "openai:search",
            "upstream_stream_policy",
            json!("force_stream"),
        ),
        ("openai:search", "upstreamStreamPolicy", json!(true)),
        ("/v1/alpha/search", "upstream_stream", json!("sse")),
    ] {
        let config = json!({(key): value});
        assert!(validate_admin_endpoint_stream_policy(api_format, Some(&config),).is_err());
    }
}

#[test]
fn search_endpoint_accepts_non_streaming_and_unrelated_config() {
    assert!(validate_admin_endpoint_stream_policy(
        "openai:search",
        Some(&json!({"upstream_stream_policy": "force_non_stream"})),
    )
    .is_ok());
    assert!(validate_admin_endpoint_stream_policy(
        "openai:responses",
        Some(&json!({"upstream_stream_policy": "force_stream"})),
    )
    .is_ok());
}
