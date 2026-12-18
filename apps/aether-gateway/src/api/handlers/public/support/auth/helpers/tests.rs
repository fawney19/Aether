use super::{auth_refresh_cookie_secure_from_values, extract_bearer_token, extract_cookie_value};
use axum::http::{header, HeaderMap, HeaderValue};

#[test]
fn bearer_token_requires_one_unambiguous_authorization_value() {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_static("bEaReR abc.def_ghi-jkl"),
    );
    assert_eq!(
        extract_bearer_token(&headers).as_deref(),
        Some("abc.def_ghi-jkl")
    );

    headers.append(
        header::AUTHORIZATION,
        HeaderValue::from_static("Bearer second-token"),
    );
    assert_eq!(extract_bearer_token(&headers), None);

    headers.clear();
    headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_static("Bearer first-token, Bearer second-token"),
    );
    assert_eq!(extract_bearer_token(&headers), None);
}

#[test]
fn cookie_value_rejects_duplicate_cookie_names() {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        HeaderValue::from_static("theme=dark; refresh=first-token"),
    );
    assert_eq!(
        extract_cookie_value(&headers, "refresh").as_deref(),
        Some("first-token")
    );

    headers.append(
        header::COOKIE,
        HeaderValue::from_static("refresh=second-token"),
    );
    assert_eq!(extract_cookie_value(&headers, "refresh"), None);

    headers.clear();
    headers.insert(
        header::COOKIE,
        HeaderValue::from_static("refresh=first-token; refresh=second-token"),
    );
    assert_eq!(extract_cookie_value(&headers, "refresh"), None);
}

#[test]
fn refresh_cookie_secure_fails_closed_when_environment_is_missing_or_unknown() {
    assert!(auth_refresh_cookie_secure_from_values(None, None));
    assert!(auth_refresh_cookie_secure_from_values(
        None,
        Some("staging")
    ));
    assert!(auth_refresh_cookie_secure_from_values(
        Some("invalid"),
        Some("development")
    ));
}

#[test]
fn refresh_cookie_secure_allows_only_explicit_local_or_override_opt_out() {
    assert!(!auth_refresh_cookie_secure_from_values(
        None,
        Some("development")
    ));
    assert!(!auth_refresh_cookie_secure_from_values(None, Some("test")));
    assert!(!auth_refresh_cookie_secure_from_values(Some("false"), None));
    assert!(auth_refresh_cookie_secure_from_values(
        Some("true"),
        Some("development")
    ));
}
