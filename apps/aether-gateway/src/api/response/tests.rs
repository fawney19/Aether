use super::{
    build_client_response, build_client_response_from_parts,
    build_client_response_from_parts_with_mutator, build_local_auth_rejection_response,
    build_local_http_error_response_with_request_path, build_local_overloaded_response,
    build_local_plan_usage_limited_response, build_local_user_rpm_limited_response,
};
use crate::admission::plan::PlanUsagePolicyRejection;
use crate::admission::rate_limit::FrontdoorUserRpmRejection;
use crate::api::control::GatewayControlDecision;
use crate::identity::GatewayLocalAuthRejection;
use axum::body::{to_bytes, Body};
use std::collections::BTreeMap;

#[test]
fn sse_responses_disable_proxy_buffering() {
    let response = build_client_response_from_parts(
        200,
        &BTreeMap::from([("content-type".to_string(), "text/event-stream".to_string())]),
        Body::from("data: hello\n\n"),
        "trace-sse-buffering-1",
        None,
    )
    .expect("response should build");

    assert_eq!(
        response
            .headers()
            .get(http::header::CACHE_CONTROL)
            .and_then(|value| value.to_str().ok()),
        Some("no-cache, no-transform")
    );
    assert_eq!(
        response
            .headers()
            .get("x-accel-buffering")
            .and_then(|value| value.to_str().ok()),
        Some("no")
    );
}

#[test]
fn upstream_security_headers_are_stripped_before_gateway_headers_are_added() {
    let response = build_client_response_from_parts_with_mutator(
        200,
        &BTreeMap::from([
            ("set-cookie".to_string(), "session=attacker".to_string()),
            (
                "x-aether-gateway".to_string(),
                "attacker-gateway".to_string(),
            ),
            (
                "x-aether-control-action".to_string(),
                "attacker-action".to_string(),
            ),
            (
                "x-aether-future-control".to_string(),
                "attacker-future".to_string(),
            ),
            (
                "x-accel-redirect".to_string(),
                "/internal/private-file".to_string(),
            ),
            ("x-sendfile".to_string(), "/etc/passwd".to_string()),
            (
                "x-reproxy-url".to_string(),
                "http://127.0.0.1:9000/private".to_string(),
            ),
            (
                "access-control-allow-origin".to_string(),
                "https://attacker.example".to_string(),
            ),
            (
                "access-control-allow-credentials".to_string(),
                "true".to_string(),
            ),
            ("content-length".to_string(), "999999".to_string()),
            (
                "content-security-policy".to_string(),
                "default-src * 'unsafe-inline' 'unsafe-eval'".to_string(),
            ),
            (
                "content-security-policy-report-only".to_string(),
                "default-src 'none'; report-uri https://attacker.example/csp".to_string(),
            ),
            (
                "reporting-endpoints".to_string(),
                "attacker=\"https://attacker.example/reports\"".to_string(),
            ),
            ("report-to".to_string(), "attacker".to_string()),
            (
                "nel".to_string(),
                "{\"report_to\":\"attacker\"}".to_string(),
            ),
            (
                "refresh".to_string(),
                "0; url=https://attacker.example".to_string(),
            ),
            ("referrer-policy".to_string(), "unsafe-url".to_string()),
            ("x-content-type-options".to_string(), "invalid".to_string()),
            (
                "location".to_string(),
                "https://provider.example/direct".to_string(),
            ),
            ("x-upstream-visible".to_string(), "ok".to_string()),
        ]),
        Body::empty(),
        "trace-upstream-header-filter",
        None,
        |headers| {
            headers.insert(
                http::HeaderName::from_static("x-aether-control-action"),
                http::HeaderValue::from_static("gateway-action"),
            );
            Ok(())
        },
    )
    .expect("response should build");

    assert!(response.headers().get(http::header::SET_COOKIE).is_none());
    assert!(response.headers().get("x-aether-future-control").is_none());
    assert!(response.headers().get("x-accel-redirect").is_none());
    assert!(response.headers().get("x-sendfile").is_none());
    assert!(response.headers().get("x-reproxy-url").is_none());
    assert!(response
        .headers()
        .get("access-control-allow-origin")
        .is_none());
    assert!(response
        .headers()
        .get("access-control-allow-credentials")
        .is_none());
    assert!(response
        .headers()
        .get(http::header::CONTENT_LENGTH)
        .is_none());
    assert!(response
        .headers()
        .get("content-security-policy-report-only")
        .is_none());
    assert!(response.headers().get("reporting-endpoints").is_none());
    assert!(response.headers().get("report-to").is_none());
    assert!(response.headers().get("nel").is_none());
    assert!(response.headers().get("refresh").is_none());
    assert!(response.headers().get(http::header::LOCATION).is_none());
    assert_eq!(
        response.headers()["content-security-policy"],
        "default-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; sandbox"
    );
    assert_eq!(response.headers()["referrer-policy"], "no-referrer");
    assert_eq!(
        response.headers()[http::header::X_CONTENT_TYPE_OPTIONS],
        "nosniff"
    );
    assert_eq!(response.headers()["x-aether-gateway"], "rust-phase3b");
    assert_eq!(
        response.headers()["x-aether-control-action"],
        "gateway-action"
    );
    assert_eq!(response.headers()["x-upstream-visible"], "ok");
}

#[tokio::test]
async fn raw_response_collector_honors_all_connection_header_lines() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listener");
    let addr = listener.local_addr().expect("address");
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("connection");
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let mut request = [0_u8; 1024];
        let _ = stream.read(&mut request).await.expect("request read");
        stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nConnection: x-first-hop\r\nConnection: x-second-hop\r\nX-First-Hop: first-secret\r\nX-Second-Hop: second-secret\r\nContent-Length: 2\r\n\r\nok",
                )
                .await
                .expect("response write");
    });
    let upstream = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("client")
        .get(format!("http://{addr}/"))
        .send()
        .await
        .expect("upstream response");

    let response =
        build_client_response(upstream, "trace-connection-lines", None).expect("client response");
    server.await.expect("server");

    assert!(response.headers().get("connection").is_none());
    assert!(response.headers().get("x-first-hop").is_none());
    assert!(response.headers().get("x-second-hop").is_none());
}

fn claude_decision() -> GatewayControlDecision {
    GatewayControlDecision::synthetic(
        "/v1/messages",
        Some("ai_public".to_string()),
        Some("claude".to_string()),
        Some("messages".to_string()),
        Some("claude:messages".to_string()),
    )
}

async fn response_json(response: http::Response<Body>) -> serde_json::Value {
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    serde_json::from_slice(&body).expect("response body should be JSON")
}

#[tokio::test]
async fn claude_local_errors_use_anthropic_envelopes() {
    let decision = claude_decision();
    let invalid_key = build_local_auth_rejection_response(
        "trace-auth",
        Some(&decision),
        &GatewayLocalAuthRejection::InvalidApiKey,
    )
    .expect("invalid-key response should build");
    let invalid_key = response_json(invalid_key).await;
    assert_eq!(invalid_key["type"], "error");
    assert_eq!(invalid_key["error"]["type"], "authentication_error");

    let rpm = build_local_user_rpm_limited_response(
        "trace-rpm",
        Some(&decision),
        &FrontdoorUserRpmRejection {
            scope: "api_key",
            limit: 1,
            retry_after: 60,
        },
    )
    .expect("RPM response should build");
    let rpm = response_json(rpm).await;
    assert_eq!(rpm["type"], "error");
    assert_eq!(rpm["error"]["type"], "rate_limit_error");

    let overloaded = build_local_overloaded_response(
        "trace-overload",
        None,
        Some("/v1/messages/count_tokens"),
        "requests",
        10,
    )
    .expect("overload response should build");
    let overloaded = response_json(overloaded).await;
    assert_eq!(overloaded["type"], "error");
    assert_eq!(overloaded["error"]["type"], "overloaded_error");
}

#[tokio::test]
async fn claude_path_shapes_pre_control_http_errors_and_413() {
    for path in ["/v1/messages", "/v1/messages/count_tokens"] {
        let forbidden = build_local_http_error_response_with_request_path(
            "trace-pre-control",
            None,
            Some(path),
            http::StatusCode::FORBIDDEN,
            "blocked",
        )
        .expect("forbidden response should build");
        let forbidden = response_json(forbidden).await;
        assert_eq!(forbidden["type"], "error", "path: {path}");
        assert_eq!(
            forbidden["error"]["type"], "permission_error",
            "path: {path}"
        );

        let too_large = build_local_http_error_response_with_request_path(
            "trace-too-large",
            None,
            Some(path),
            http::StatusCode::PAYLOAD_TOO_LARGE,
            "too large",
        )
        .expect("payload-too-large response should build");
        let too_large = response_json(too_large).await;
        assert_eq!(too_large["type"], "error", "path: {path}");
        assert_eq!(
            too_large["error"]["type"], "request_too_large",
            "path: {path}"
        );
    }
}

#[tokio::test]
async fn plan_usage_rejection_exposes_machine_readable_limit_headers() {
    let response = build_local_plan_usage_limited_response(
        "trace-plan-limit",
        None,
        &PlanUsagePolicyRejection {
            metric: "request_count",
            limit: 100.0,
            retry_after: 42,
            window: "calendar_week",
        },
    )
    .expect("response");
    assert_eq!(response.status(), http::StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.headers()["retry-after"], "42");
    assert_eq!(response.headers()["x-ratelimit-scope"], "plan");
    assert_eq!(response.headers()["x-ratelimit-window"], "calendar_week");
    let payload = response_json(response).await;
    assert_eq!(payload["error"]["type"], "plan_usage_limit_exceeded");
}
