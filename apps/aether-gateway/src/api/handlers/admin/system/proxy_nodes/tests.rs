use super::*;

#[test]
fn proxy_auth_url_construction_never_falls_back_to_unauthenticated() {
    assert_eq!(
        proxy_url_with_auth("http://proxy.example:8080", None, None).as_deref(),
        Some("http://proxy.example:8080/")
    );
    assert_eq!(
        proxy_url_with_auth("http://proxy.example:8080", None, Some("secret")).as_deref(),
        Some("http://:secret@proxy.example:8080/")
    );
    assert!(proxy_url_with_auth("not a proxy url", Some("alice"), Some("secret")).is_none());
    assert!(proxy_url_with_auth("mailto:proxy@example.com", Some("alice"), None).is_none());
}

#[test]
fn manual_proxy_endpoint_accepts_only_an_origin_without_ambiguous_components() {
    for value in [
        "http://proxy.example:8080/path",
        "http://proxy.example:8080?token=secret",
        "http://proxy.example:8080#fragment",
        "http://alice:password@proxy.example:8080",
        "file:///tmp/proxy",
    ] {
        assert!(
            parse_manual_proxy_endpoint(value, "proxy_url").is_err(),
            "proxy URL should be rejected: {value}"
        );
    }

    for value in [
        "http://proxy.example:8080",
        "https://proxy.example:8443/",
        "socks5://proxy.example:1080",
        "socks5h://proxy.example:1080",
    ] {
        assert!(
            parse_manual_proxy_endpoint(value, "proxy_url").is_ok(),
            "proxy origin should be accepted: {value}"
        );
    }
}

#[test]
fn proxy_connectivity_errors_are_projected_without_sensitive_details() {
    let details = [
        "request failed for https://alice:proxy-secret@10.0.0.8/probe?access_token=query-secret",
        "Bearer bearer-secret\r\nx-injected: true",
        "failed to open /private/var/proxy-secret.pem",
    ];

    for detail in details {
        let projected = sanitize_proxy_error(detail);
        for secret in [
            "alice",
            "proxy-secret",
            "10.0.0.8",
            "query-secret",
            "bearer-secret",
            "x-injected",
            "/private/var",
        ] {
            assert!(!projected.contains(secret), "leaked {secret}: {projected}");
        }
        assert!(!projected.contains(['\r', '\n']));
    }

    assert_eq!(
        sanitize_proxy_error("connection timed out for https://secret.internal"),
        "代理探测超时"
    );
    assert_eq!(
        sanitize_proxy_error("DNS connect error for http://10.0.0.2"),
        "代理连接失败"
    );
}

#[test]
fn proxy_probe_status_error_does_not_echo_untrusted_body() {
    let detail = format_proxy_probe_status_error(
        reqwest::StatusCode::BAD_GATEWAY,
        "Bearer upstream-secret at http://10.0.0.9/private?token=query-secret",
    );

    assert_eq!(detail, "代理探测返回 HTTP 502");
    assert_eq!(sanitize_proxy_error(&detail), detail);
    assert!(!detail.contains("upstream-secret"));
    assert!(!detail.contains("10.0.0.9"));
}

#[test]
fn proxy_probe_exit_ip_only_accepts_ip_addresses() {
    assert_eq!(
        parse_proxy_probe_exit_ip("fl=1\nip=2001:db8::1\nts=2"),
        Some("2001:db8::1".to_string())
    );
    assert_eq!(
        parse_proxy_probe_exit_ip("ip=Bearer upstream-secret\nx=1"),
        None
    );
}

#[tokio::test]
async fn proxy_install_internal_error_response_hides_internal_details() {
    let response = proxy_install_internal_error_response(
        "secret-bearing operation https://internal.example/token",
        "Bearer super-secret",
    );

    assert_eq!(response.status(), http::StatusCode::INTERNAL_SERVER_ERROR);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("internal error response body should be readable");
    let payload: Value =
        serde_json::from_slice(&body).expect("internal error response should be JSON");

    assert_eq!(
        payload,
        json!({ "detail": PROXY_INSTALL_INTERNAL_ERROR_DETAIL })
    );
    let body = String::from_utf8_lossy(&body);
    assert!(!body.contains("internal.example"));
    assert!(!body.contains("super-secret"));
}
