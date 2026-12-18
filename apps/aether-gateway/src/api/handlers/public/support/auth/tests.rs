use super::{
    build_auth_internal_error_response, maybe_build_local_auth_response, verify_auth_password,
    AppState, GatewayPublicRequestContext, AUTH_DUMMY_PASSWORD_HASH,
};
use crate::api::control::GatewayControlDecision;
use axum::body::to_bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use std::net::{IpAddr, Ipv4Addr};

#[tokio::test]
async fn auth_dummy_password_hash_has_fixed_bcrypt_work() {
    assert!(verify_auth_password("secret123", AUTH_DUMMY_PASSWORD_HASH)
        .await
        .expect("password worker should complete"));
    assert!(
        !verify_auth_password("incorrect-password", AUTH_DUMMY_PASSWORD_HASH)
            .await
            .expect("password worker should complete")
    );
}

#[tokio::test]
async fn auth_internal_error_response_does_not_expose_error_detail() {
    let response = build_auth_internal_error_response(
        "auth_internal_error_response_test",
        "database secret diagnostic",
        false,
    );
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body should read");
    let payload: serde_json::Value = serde_json::from_slice(&body).expect("json body should parse");
    assert_eq!(payload["detail"], "服务暂不可用，请稍后重试");
    assert!(!String::from_utf8_lossy(&body).contains("database secret diagnostic"));
}

fn request_context(method: Method, uri: &str, route_kind: &str) -> GatewayPublicRequestContext {
    GatewayPublicRequestContext::from_request_parts(
        "trace-auth-unhandled",
        &method,
        &uri.parse::<Uri>().expect("uri should parse"),
        &HeaderMap::new(),
        Some(GatewayControlDecision::synthetic(
            uri,
            Some("public_support".to_string()),
            Some("auth".to_string()),
            Some(route_kind.to_string()),
            Some("user:auth".to_string()),
        )),
    )
}

#[tokio::test]
async fn auth_unhandled_route_returns_local_not_implemented_response() {
    let state = AppState::new().expect("gateway should build");
    let request_context = request_context(Method::POST, "/api/auth/login/history", "login");
    let response = maybe_build_local_auth_response(
        &state,
        &request_context,
        &HeaderMap::new(),
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        None,
    )
    .await
    .expect("auth handler should return response");

    assert_eq!(response.status(), StatusCode::NOT_IMPLEMENTED);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body should read");
    let payload: serde_json::Value = serde_json::from_slice(&body).expect("json body should parse");
    assert_eq!(
        payload["detail"],
        "public support route not implemented in rust frontdoor"
    );
    assert_eq!(payload["route_family"], "auth");
    assert_eq!(payload["route_kind"], "login");
    assert_eq!(payload["request_path"], "/api/auth/login/history");
}
