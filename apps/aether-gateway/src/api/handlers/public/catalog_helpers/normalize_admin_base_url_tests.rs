use super::normalize_admin_base_url;

#[test]
fn endpoint_base_url_rejects_embedded_credentials_and_hidden_suffixes() {
    for value in [
        "https://user:password@api.example.test/v1",
        "https://api.example.test/v1?key=secret",
        "https://api.example.test/v1#secret",
        "http://user:password@api.example.test/v1",
        "http://api.example.test/v1?key=secret",
        "http://api.example.test/v1#secret",
        "ftp://api.example.test/v1",
        "file:///v1",
        "api.example.test/v1",
        "",
        "https://",
        "http://",
        "https://api.example.test:invalid/v1",
    ] {
        assert!(normalize_admin_base_url(value).is_err(), "accepted {value}");
    }
}

#[test]
fn endpoint_base_url_accepts_remote_http_hosts() {
    for (raw_url, expected) in [
        (
            " HTTP://API.EXAMPLE.TEST:8080/v1/ ",
            "http://api.example.test:8080/v1",
        ),
        ("http://8.8.8.8:8080/v1/", "http://8.8.8.8:8080/v1"),
        ("http://10.0.0.1:8080/v1/", "http://10.0.0.1:8080/v1"),
        (
            "http://[2606:4700:4700::1111]:8080/v1/",
            "http://[2606:4700:4700::1111]:8080/v1",
        ),
    ] {
        assert_eq!(
            normalize_admin_base_url(raw_url).expect("HTTP base URL should be accepted"),
            expected,
        );
    }
}

#[test]
fn endpoint_base_url_is_parsed_and_normalized() {
    assert_eq!(
        normalize_admin_base_url(" HTTPS://API.EXAMPLE.TEST/v1/ ").expect("valid base URL"),
        "https://api.example.test/v1"
    );
    assert_eq!(
        normalize_admin_base_url("http://127.0.0.1:18181/v1/")
            .expect("literal loopback HTTP should remain available"),
        "http://127.0.0.1:18181/v1"
    );
    assert_eq!(
        normalize_admin_base_url("http://[::1]:18181/v1/")
            .expect("IPv6 loopback HTTP should remain available"),
        "http://[::1]:18181/v1"
    );
}
