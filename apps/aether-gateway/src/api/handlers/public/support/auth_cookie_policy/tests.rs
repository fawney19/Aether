use super::{refresh_cookie_secure_for_request, rewrite_refresh_cookie};
use axum::http::{header, HeaderMap, HeaderValue};

fn headers(origin: Option<&str>, forwarded_proto: Option<&str>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Some(origin) = origin {
        headers.insert(header::ORIGIN, HeaderValue::from_str(origin).unwrap());
    }
    if let Some(proto) = forwarded_proto {
        headers.insert("x-forwarded-proto", HeaderValue::from_str(proto).unwrap());
    }
    headers
}

#[test]
fn refresh_cookie_auto_detects_same_origin_http_and_https() {
    for (origin, host, secure) in [
        ("http://aether.test:8084", "aether.test:8084", false),
        ("http://aether.test", "aether.test:80", false),
        ("http://[2001:db8::1]:8084", "[2001:db8::1]:8084", false),
        ("https://aether.test", "aether.test", true),
    ] {
        assert_eq!(
            refresh_cookie_secure_for_request(
                &headers(Some(origin), None),
                Some(host),
                false,
                None,
                None,
                true,
            ),
            secure,
            "{origin}",
        );
    }
    assert!(refresh_cookie_secure_for_request(
        &headers(Some("https://aether.test"), None),
        Some("aether.test"),
        false,
        None,
        None,
        false,
    ));
}

#[test]
fn refresh_cookie_does_not_infer_http_from_other_or_invalid_origins() {
    for origin in [
        "http://other.test",
        "http://aether.test:8085",
        "null",
        "http://user@aether.test:8084",
        "http://aether.test:8084/path",
        "http://aether.test:8084?query",
        "http://aether.test:8084#fragment",
        "http://aether.test:8084, https://aether.test:8084",
        "file:///tmp/test",
    ] {
        assert!(
            refresh_cookie_secure_for_request(
                &headers(Some(origin), None),
                Some("aether.test:8084"),
                false,
                None,
                None,
                true,
            ),
            "{origin}"
        );
    }
    let mut duplicate = headers(Some("http://aether.test:8084"), None);
    duplicate.append(
        header::ORIGIN,
        HeaderValue::from_static("https://aether.test:8084"),
    );
    assert!(refresh_cookie_secure_for_request(
        &duplicate,
        Some("aether.test:8084"),
        false,
        None,
        None,
        true,
    ));
}

#[test]
fn refresh_cookie_only_trusts_forwarded_protocol_from_trusted_peers() {
    for (proto, trusted, secure) in [
        ("http", true, false),
        ("https", true, true),
        ("http", false, true),
        ("https", false, true),
        ("https, http", true, false),
        ("http, https", true, true),
        ("ftp", true, true),
        ("http,", true, true),
    ] {
        assert_eq!(
            refresh_cookie_secure_for_request(
                &headers(None, Some(proto)),
                Some("aether.test"),
                trusted,
                None,
                None,
                true,
            ),
            secure,
            "{proto}, trusted={trusted}"
        );
    }
    let mut chained = headers(None, Some("http, http"));
    chained.append("x-forwarded-proto", HeaderValue::from_static("https"));
    assert!(refresh_cookie_secure_for_request(
        &chained,
        Some("aether.test"),
        true,
        None,
        None,
        true,
    ));
}

#[test]
fn refresh_cookie_https_evidence_prevents_automatic_downgrade() {
    for (origin, proto, public_url) in [
        ("https://aether.test", "http", None),
        ("http://aether.test", "https", None),
        ("http://aether.test", "http", Some("https://aether.test")),
    ] {
        assert!(refresh_cookie_secure_for_request(
            &headers(Some(origin), Some(proto)),
            Some("aether.test"),
            true,
            None,
            public_url,
            true,
        ));
    }
}

#[test]
fn refresh_cookie_preserves_explicit_overrides_and_unknown_defaults() {
    for (explicit, secure) in [
        ("true", true),
        ("FALSE", false),
        ("invalid", true),
        ("", true),
    ] {
        assert_eq!(
            refresh_cookie_secure_for_request(
                &headers(Some("http://aether.test"), None),
                Some("aether.test"),
                false,
                Some(explicit),
                None,
                true,
            ),
            secure
        );
    }
    assert!(!refresh_cookie_secure_for_request(
        &headers(Some("https://aether.test"), None),
        Some("aether.test"),
        false,
        Some("false"),
        None,
        true,
    ));
    for fallback in [false, true] {
        assert_eq!(
            refresh_cookie_secure_for_request(
                &HeaderMap::new(),
                Some("aether.test"),
                false,
                None,
                None,
                fallback,
            ),
            fallback
        );
    }
}

#[test]
fn refresh_cookie_accepts_an_explicit_public_http_origin() {
    assert!(!refresh_cookie_secure_for_request(
        &HeaderMap::new(),
        Some("internal:8084"),
        false,
        None,
        Some("http://aether.test"),
        true,
    ));
    assert!(refresh_cookie_secure_for_request(
        &headers(Some("https://aether.test"), None),
        Some("internal:8084"),
        false,
        None,
        Some("http://aether.test"),
        true,
    ));
}

#[test]
fn refresh_cookie_rewrite_preserves_secret_path_expiry_and_httponly() {
    let mut cookie = HeaderValue::from_static(
            "aether_refresh_token=secret; Path=/api/auth; HttpOnly; SameSite=None; Max-Age=604800; Secure",
        );
    cookie.set_sensitive(true);
    let rewritten = rewrite_refresh_cookie(&cookie, "aether_refresh_token", false);
    assert_eq!(
        rewritten.to_str().unwrap(),
        "aether_refresh_token=secret; Path=/api/auth; HttpOnly; SameSite=Lax; Max-Age=604800"
    );
    assert!(rewritten.is_sensitive());
    assert_eq!(
        rewrite_refresh_cookie(&cookie, "aether_refresh_token", true),
        cookie
    );
}

#[test]
fn refresh_cookie_rewrite_also_clears_http_cookies() {
    let cookie = HeaderValue::from_static(
        "aether_refresh_token=; Path=/api/auth; HttpOnly; SameSite=None; Max-Age=0; Secure",
    );
    assert_eq!(
        rewrite_refresh_cookie(&cookie, "aether_refresh_token", false)
            .to_str()
            .unwrap(),
        "aether_refresh_token=; Path=/api/auth; HttpOnly; SameSite=Lax; Max-Age=0"
    );
}

#[test]
fn refresh_cookie_rewrite_preserves_other_cookies_and_strict_policy() {
    let unrelated = HeaderValue::from_static("oauth_binding=secret; Path=/; Secure; HttpOnly");
    assert_eq!(
        rewrite_refresh_cookie(&unrelated, "aether_refresh_token", false),
        unrelated
    );
    let strict = HeaderValue::from_static(
        "custom_refresh=secret; Path=/api/auth; HttpOnly; SameSite=Strict",
    );
    assert_eq!(
        rewrite_refresh_cookie(&strict, "custom_refresh", false),
        strict
    );
    assert!(rewrite_refresh_cookie(&strict, "custom_refresh", true)
        .to_str()
        .unwrap()
        .ends_with("; Secure"));
    let prefixed =
        HeaderValue::from_static("__Secure-refresh=secret; HttpOnly; SameSite=None; Secure");
    assert_eq!(
        rewrite_refresh_cookie(&prefixed, "__Secure-refresh", false),
        prefixed
    );
}
