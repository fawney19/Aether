use super::{build_auth_error_response, build_auth_json_response};
use axum::body::to_bytes;

#[tokio::test]
async fn public_server_errors_never_return_internal_details() {
    let response = build_auth_error_response(
        http::StatusCode::INTERNAL_SERVER_ERROR,
        "database failed for https://user:password@db.example?token=secret",
        false,
    );
    let body = to_bytes(response.into_body(), 4096).await.expect("body");
    let encoded = String::from_utf8_lossy(&body);
    assert!(encoded.contains("服务暂不可用"));
    for secret in ["user", "password", "token", "db.example"] {
        assert!(!encoded.contains(secret), "leaked {secret}");
    }
}

#[test]
fn cookie_authenticated_responses_are_never_cacheable() {
    let response = build_auth_json_response(
        http::StatusCode::OK,
        serde_json::json!({ "access_token": "secret" }),
        Some("session=secret; HttpOnly".to_string()),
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
