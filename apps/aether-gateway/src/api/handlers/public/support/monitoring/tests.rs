use super::{maybe_build_local_user_monitoring_response, AppState, GatewayPublicRequestContext};
use crate::api::control::GatewayControlDecision;
use axum::body::to_bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri};

fn request_context(method: Method, uri: &str, route_kind: &str) -> GatewayPublicRequestContext {
    GatewayPublicRequestContext::from_request_parts(
        "trace-monitoring-unhandled",
        &method,
        &uri.parse::<Uri>().expect("uri should parse"),
        &HeaderMap::new(),
        Some(GatewayControlDecision::synthetic(
            uri,
            Some("public_support".to_string()),
            Some("monitoring_user".to_string()),
            Some(route_kind.to_string()),
            Some("user:monitoring".to_string()),
        )),
    )
}

#[tokio::test]
async fn monitoring_unhandled_route_returns_local_not_implemented_response() {
    let state = AppState::new().expect("gateway should build");
    let request_context = request_context(
        Method::GET,
        "/api/monitoring/my-audit-logs/history",
        "audit_logs",
    );
    let response =
        maybe_build_local_user_monitoring_response(&state, &request_context, &HeaderMap::new())
            .await
            .expect("monitoring handler should return response");

    assert_eq!(response.status(), StatusCode::NOT_IMPLEMENTED);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body should read");
    let payload: serde_json::Value = serde_json::from_slice(&body).expect("json body should parse");
    assert_eq!(
        payload["detail"],
        "public support route not implemented in rust frontdoor"
    );
    assert_eq!(payload["route_family"], "monitoring_user");
    assert_eq!(payload["route_kind"], "audit_logs");
    assert_eq!(
        payload["request_path"],
        "/api/monitoring/my-audit-logs/history"
    );
}
