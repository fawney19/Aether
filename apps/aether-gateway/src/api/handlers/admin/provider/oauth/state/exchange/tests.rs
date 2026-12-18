use super::provider_oauth_transport_error_detail;

#[test]
fn provider_oauth_transport_error_does_not_reflect_network_details() {
    let detail = provider_oauth_transport_error_detail(
            "token exchange 失败",
            "request failed for https://user:pass@example.test/token?secret=value authorization=Bearer upstream-secret",
        );

    assert_eq!(detail, "token exchange 失败");
    assert!(!detail.contains("upstream-secret"));
    assert!(!detail.contains("user:pass"));
}
