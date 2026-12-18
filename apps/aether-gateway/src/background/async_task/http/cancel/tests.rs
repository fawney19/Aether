use std::collections::BTreeMap;

use aether_contracts::{
    ExecutionError, ExecutionErrorKind, ExecutionPhase, ExecutionResult, ResponseBody,
};
use axum::body::to_bytes;
use serde_json::json;

use super::build_video_task_cancel_upstream_error_response;

#[tokio::test]
async fn cancellation_upstream_errors_do_not_expose_runtime_payloads() {
    let result = ExecutionResult {
        request_id: "cancel-secret-request-id".to_string(),
        candidate_id: Some("cancel-secret-candidate-id".to_string()),
        status_code: 502,
        headers: BTreeMap::from([(
            "x-internal-secret".to_string(),
            "cancel-secret-header".to_string(),
        )]),
        response_observation: None,
        body: Some(ResponseBody {
            json_body: Some(json!({
                "error": {
                    "message": "cancel-secret-upstream-body",
                }
            })),
            body_bytes_b64: None,
        }),
        telemetry: None,
        error: Some(ExecutionError {
            kind: ExecutionErrorKind::Upstream5xx,
            phase: ExecutionPhase::FirstByte,
            message: "cancel-secret-runtime-error".to_string(),
            upstream_status: Some(502),
            retryable: true,
            failover_recommended: false,
        }),
    };

    let response = build_video_task_cancel_upstream_error_response(&result);
    assert_eq!(response.status(), axum::http::StatusCode::BAD_GATEWAY);
    assert!(response.headers().get("x-internal-secret").is_none());
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    let payload: serde_json::Value =
        serde_json::from_slice(&body).expect("response body should parse");

    assert_eq!(
        payload,
        json!({
            "error": {
                "message": "video cancellation upstream returned HTTP 502",
            }
        })
    );
    let body = String::from_utf8(body.to_vec()).expect("response body should be utf-8");
    assert!(!body.contains("cancel-secret"));
}
