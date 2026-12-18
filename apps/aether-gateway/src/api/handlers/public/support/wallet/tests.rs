use super::{
    build_wallet_recharge_storage_unavailable_response,
    build_wallet_refund_storage_unavailable_response,
};
use axum::body::to_bytes;
use axum::http;
use serde_json::json;

#[tokio::test]
async fn wallet_recharge_storage_unavailable_response_is_explicit_local_503() {
    let response = build_wallet_recharge_storage_unavailable_response();

    assert_eq!(response.status(), http::StatusCode::SERVICE_UNAVAILABLE);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body should read");
    let payload: serde_json::Value = serde_json::from_slice(&body).expect("json body should parse");
    assert_eq!(payload, json!({ "detail": "服务暂不可用，请稍后重试" }));
}

#[tokio::test]
async fn wallet_refund_storage_unavailable_response_is_explicit_local_503() {
    let response = build_wallet_refund_storage_unavailable_response();

    assert_eq!(response.status(), http::StatusCode::SERVICE_UNAVAILABLE);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body should read");
    let payload: serde_json::Value = serde_json::from_slice(&body).expect("json body should parse");
    assert_eq!(payload, json!({ "detail": "服务暂不可用，请稍后重试" }));
}
