use super::*;

#[test]
fn login_browser_binding_uses_a_hash_and_constant_time_match() {
    let binding = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let hash = browser_binding_hash(binding);
    assert_ne!(hash, binding);
    assert_eq!(hash.len(), 64);
    assert!(browser_binding_matches(Some(&hash), Some(binding)));
    assert!(!browser_binding_matches(Some(&hash), Some("wrong-binding")));
    assert!(!browser_binding_matches(None, Some(binding)));
    assert!(!browser_binding_matches(Some("malformed"), Some(binding)));
}

#[test]
fn secure_login_cookie_uses_host_prefix_and_required_scope() {
    let state_nonce = "state-nonce";
    let binding = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let cookie_name = oauth_login_cookie_name_for_security(state_nonce, true);
    let set_cookie = build_oauth_login_cookie_header_for_security(state_nonce, binding, true);
    assert!(set_cookie.starts_with(&format!("{cookie_name}=")));
    assert!(cookie_name
        .strip_prefix(OAUTH_LOGIN_HOST_COOKIE_NAME_PREFIX)
        .is_some_and(
            |suffix| suffix.len() == 64 && suffix.chars().all(|ch| ch.is_ascii_hexdigit())
        ));
    assert!(set_cookie.contains("Path=/"));
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Lax"));
    assert!(set_cookie.contains("Max-Age=600"));
    assert!(set_cookie.contains("Secure"));
    assert!(!set_cookie.contains("Domain="));

    let clear_cookie = build_oauth_login_cookie_clear_header_for_security(state_nonce, true);
    assert!(clear_cookie.starts_with(&format!("{cookie_name}=;")));
    assert!(clear_cookie.contains("Path=/"));
    assert!(clear_cookie.contains("Max-Age=0"));
    assert!(clear_cookie.contains("Secure"));
    assert!(!clear_cookie.contains("Domain="));
    assert!(!clear_cookie.contains("aether_refresh_token"));
}

#[test]
fn insecure_local_login_cookie_keeps_legacy_name_and_narrow_path() {
    let state_nonce = "state-nonce";
    let binding = "local-binding";
    let cookie_name = oauth_login_cookie_name_for_security(state_nonce, false);
    let set_cookie = build_oauth_login_cookie_header_for_security(state_nonce, binding, false);

    assert!(cookie_name.starts_with(OAUTH_LOGIN_COOKIE_NAME_PREFIX));
    assert!(!cookie_name.starts_with(OAUTH_LOGIN_HOST_COOKIE_NAME_PREFIX));
    assert!(set_cookie.starts_with(&format!("{cookie_name}=")));
    assert!(set_cookie.contains("Path=/api/oauth"));
    assert!(!set_cookie.contains("Secure"));
    assert!(!set_cookie.contains("Domain="));

    let clear_cookie = build_oauth_login_cookie_clear_header_for_security(state_nonce, false);
    assert!(clear_cookie.starts_with(&format!("{cookie_name}=;")));
    assert!(clear_cookie.contains("Path=/api/oauth"));
    assert!(!clear_cookie.contains("Secure"));
    assert!(!clear_cookie.contains("Domain="));
}

#[test]
fn login_cookie_names_are_distinct_per_state_nonce() {
    let first = oauth_login_cookie_name_for_security("first-state", true);
    let second = oauth_login_cookie_name_for_security("second-state", true);

    assert_ne!(first, second);
    assert_ne!(
        build_oauth_login_cookie_clear_header_for_security("first-state", true),
        build_oauth_login_cookie_clear_header_for_security("second-state", true)
    );
}

#[test]
fn oauth_provider_paths_require_exactly_one_provider_segment() {
    assert_eq!(
        public_oauth_provider_from_path("/api/oauth/LinuxDo/authorize", "authorize"),
        Some("linuxdo".to_string())
    );
    assert_eq!(
        user_oauth_provider_from_path("/api/user/oauth/LinuxDo/bind-token", "bind-token"),
        Some("linuxdo".to_string())
    );
    assert_eq!(
        user_oauth_provider_from_path_without_suffix("/api/user/oauth/LinuxDo"),
        Some("linuxdo".to_string())
    );

    for path in [
        "/api/oauth/linuxdo/extra/authorize",
        "/api/oauth//authorize",
        "/api/oauth/linuxdo//authorize",
    ] {
        assert_eq!(public_oauth_provider_from_path(path, "authorize"), None);
    }
    for path in [
        "/api/user/oauth/linuxdo/extra/bind-token",
        "/api/user/oauth//bind-token",
        "/api/user/oauth/linuxdo//bind-token",
    ] {
        assert_eq!(user_oauth_provider_from_path(path, "bind-token"), None);
    }
    for path in [
        "/api/user/oauth/",
        "/api/user/oauth/   ",
        "/api/user/oauth/linuxdo/extra",
    ] {
        assert_eq!(user_oauth_provider_from_path_without_suffix(path), None);
    }
}

#[test]
fn oauth_callback_rejects_duplicate_security_parameters() {
    assert_eq!(
        callback_params(Some("state=first&state=second")),
        Err(CallbackParamsError::DuplicateState)
    );
    assert_eq!(
        callback_params(Some("state=first&st%61te=second")),
        Err(CallbackParamsError::DuplicateState)
    );
    for query in [
        "state=state&code=first&code=second",
        "state=state&error=first&error=second",
    ] {
        assert_eq!(
            callback_params(Some(query)),
            Err(CallbackParamsError::DuplicateCallbackParameter)
        );
    }

    let params = callback_params(Some("state=state&code=code"))
        .expect("unique callback parameters should parse");
    assert_eq!(params.get("state").map(String::as_str), Some("state"));
    assert_eq!(params.get("code").map(String::as_str), Some("code"));
}

#[test]
fn redirect_location_appends_parameters_to_relative_targets() {
    let location = build_redirect_location(
        "/auth/callback",
        Some(RedirectParams::Query(vec![(
            "error_code",
            "invalid_state".to_string(),
        )])),
    );
    assert_eq!(location, "/auth/callback?error_code=invalid_state");

    let location = build_redirect_location(
        "/auth/callback?existing=1#old",
        Some(RedirectParams::Query(vec![(
            "error_code",
            "provider unavailable".to_string(),
        )])),
    );
    assert_eq!(
        location,
        "/auth/callback?existing=1&error_code=provider+unavailable#old"
    );
}

#[test]
fn oauth_login_success_redirect_keeps_cookie_but_carries_no_access_token() {
    let login_response = Response::builder()
        .status(http::StatusCode::OK)
        .header(
            SET_COOKIE,
            "aether_refresh_token=refresh-secret; Path=/api/auth; HttpOnly",
        )
        .body(Body::from(
            r#"{"access_token":"must-never-enter-callback-url"}"#,
        ))
        .expect("login response should build");
    let response = redirect_oauth_login_success(
        "https://frontend.example/auth/callback?source=oauth",
        &login_response,
    );
    let location = response
        .headers()
        .get(LOCATION)
        .and_then(|value| value.to_str().ok())
        .expect("OAuth login redirect should have a location");

    assert_eq!(
        location,
        "https://frontend.example/auth/callback?source=oauth"
    );
    assert!(!location.contains("access_token"));
    assert!(!location.contains("must-never-enter-callback-url"));
    assert!(!location.contains('#'));
    let set_cookie = response
        .headers()
        .get(SET_COOKIE)
        .and_then(|value| value.to_str().ok())
        .expect("refresh cookie should be preserved");
    assert!(set_cookie.starts_with("aether_refresh_token=refresh-secret"));
}
