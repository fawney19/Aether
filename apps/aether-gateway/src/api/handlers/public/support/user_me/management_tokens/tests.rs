use super::*;

#[test]
fn management_token_writes_require_the_current_full_admin_role() {
    assert!(users_me_management_token_write_allowed("admin"));
    assert!(!users_me_management_token_write_allowed("audit_admin"));
    assert!(!users_me_management_token_write_allowed("user"));
}

#[test]
fn plaintext_management_token_responses_are_never_cacheable() {
    let response = users_me_management_token_secret_response(
        Json(json!({ "token": "ae-secret" })).into_response(),
    );

    assert_eq!(
        response.headers().get(http::header::CACHE_CONTROL),
        Some(&http::HeaderValue::from_static("no-store"))
    );
    assert_eq!(
        response.headers().get(http::header::PRAGMA),
        Some(&http::HeaderValue::from_static("no-cache"))
    );
}
