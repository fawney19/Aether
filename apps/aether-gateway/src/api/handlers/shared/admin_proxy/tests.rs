use super::mark_sensitive_admin_response_no_store;
use axum::{http, response::IntoResponse, Json};

#[test]
fn plaintext_admin_secret_responses_are_never_cacheable() {
    let response = mark_sensitive_admin_response_no_store(
        Json(serde_json::json!({ "key": "secret" })).into_response(),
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
