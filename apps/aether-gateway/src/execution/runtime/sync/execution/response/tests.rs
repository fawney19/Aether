use super::*;

use axum::body::to_bytes;
use serde_json::json;

#[tokio::test]
async fn local_video_error_response_does_not_expose_upstream_payload_or_headers() {
    let decision = GatewayControlDecision::synthetic(
        "/v1/videos",
        Some("ai_public".to_string()),
        Some("openai".to_string()),
        Some("video".to_string()),
        Some("openai:video".to_string()),
    )
    .with_execution_runtime_candidate(true);
    let payload = GatewaySyncReportRequest {
        trace_id: "trace-payload".to_string(),
        report_kind: "openai_video_create_sync_finalize".to_string(),
        report_context: Some(json!({
            "request_id": "req_123",
        })),
        status_code: http::StatusCode::BAD_GATEWAY.as_u16(),
        headers: BTreeMap::from([
            ("content-encoding".to_string(), "gzip".to_string()),
            ("content-length".to_string(), "999".to_string()),
            (
                "x-upstream-debug".to_string(),
                "Authorization: Bearer header-secret".to_string(),
            ),
        ]),
        body_json: Some(json!({
            "error": {
                "type": "video_backend_error",
                "message": "Authorization: Bearer body-secret at https://internal.test/?key=secret",
            }
        })),
        client_body_json: None,
        body_base64: None,
        telemetry: None,
    };

    let response = maybe_build_local_video_error_response("trace-response", &decision, &payload)
        .expect("video error response should build")
        .expect("video error response should match local video error kinds");

    assert_eq!(response.status(), http::StatusCode::BAD_GATEWAY);
    assert_eq!(
        response
            .headers()
            .get(http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    assert_eq!(response.headers().get(http::header::CONTENT_ENCODING), None);
    assert_eq!(response.headers().get("x-upstream-debug"), None);
    assert_eq!(
        payload.headers.get("content-encoding").map(String::as_str),
        Some("gzip")
    );
    assert_eq!(
        payload.headers.get("content-length").map(String::as_str),
        Some("999")
    );

    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    let response_body =
        serde_json::from_slice::<serde_json::Value>(&body).expect("response body should parse");
    assert_eq!(
        response_body,
        json!({
            "error": {
                "message": "Video generation failed",
                "type": "server_error",
                "code": "server_error",
            }
        })
    );
    let encoded = response_body.to_string();
    for sensitive in ["Bearer", "body-secret", "header-secret", "internal.test"] {
        assert!(!encoded.contains(sensitive));
    }
    assert!(payload.body_json.is_some());
}

#[test]
fn gemini_video_error_response_uses_fixed_schema() {
    assert_eq!(
        local_video_error_response_body("gemini_video_create_sync_finalize", 429),
        json!({
            "error": {
                "code": 429,
                "message": "Video generation failed",
                "status": "RESOURCE_EXHAUSTED",
            }
        })
    );
}
