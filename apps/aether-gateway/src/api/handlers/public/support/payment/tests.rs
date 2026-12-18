use super::{
    build_payment_callback_processing_failed_response,
    build_payment_callback_storage_unavailable_response, PAYMENT_CALLBACK_PROCESSING_FAILED_DETAIL,
    PAYMENT_CALLBACK_STORAGE_UNAVAILABLE_DETAIL,
};
use axum::body::to_bytes;
use axum::http;
use serde_json::json;

#[tokio::test]
async fn payment_callback_storage_unavailable_response_is_explicit_local_503() {
    let response = build_payment_callback_storage_unavailable_response();

    assert_eq!(response.status(), http::StatusCode::SERVICE_UNAVAILABLE);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body should read");
    let payload: serde_json::Value = serde_json::from_slice(&body).expect("json body should parse");
    assert_eq!(
        payload,
        json!({ "detail": PAYMENT_CALLBACK_STORAGE_UNAVAILABLE_DETAIL })
    );
}

#[tokio::test]
async fn payment_callback_processing_failure_is_a_stable_public_error() {
    let response = build_payment_callback_processing_failed_response();

    assert_eq!(response.status(), http::StatusCode::INTERNAL_SERVER_ERROR);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body should read");
    let payload: serde_json::Value = serde_json::from_slice(&body).expect("json body should parse");
    assert_eq!(
        payload,
        json!({ "detail": PAYMENT_CALLBACK_PROCESSING_FAILED_DETAIL })
    );
}
