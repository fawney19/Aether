use std::collections::BTreeMap;

use aether_contracts::{ExecutionError, ExecutionErrorKind, ExecutionPhase};
use base64::Engine as _;
use serde_json::json;

use super::{
    build_stream_failure_from_execution_error, build_stream_failure_from_provider_error_body,
    build_stream_failure_report, build_stream_failure_sync_payload,
    build_stream_transport_failure_report, encode_stream_capture_with_limit,
};

#[test]
fn failure_capture_encoding_defensively_caps_an_oversized_slice() {
    let encoded = encode_stream_capture_with_limit(b"abcdef", 3)
        .expect("bounded failure capture should be encoded");
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .expect("capture should be valid base64");

    assert_eq!(decoded, b"abc");
    assert!(encode_stream_capture_with_limit(b"abc", 0).is_none());
}

#[test]
fn committed_transport_failure_has_no_upstream_status() {
    for status_code in [502, 504] {
        let failure = build_stream_transport_failure_report(
            "execution_runtime_stream_read_error",
            "upstream disconnected",
            status_code,
        );

        assert_eq!(failure.status_code, status_code);
        assert_eq!(failure.upstream_status_code, None);
        assert!(failure.transport_error);
        assert!(!failure.honor_http_failover);
    }
}

#[test]
fn precommit_protocol_error_is_transport_without_upstream_status() {
    let failure = build_stream_failure_from_execution_error(&ExecutionError {
        kind: ExecutionErrorKind::ProtocolError,
        phase: ExecutionPhase::StreamRead,
        message: "connection reset".to_string(),
        upstream_status: None,
        retryable: true,
        failover_recommended: true,
    });

    assert!(failure.transport_error);
    assert_eq!(failure.upstream_status_code, None);
    assert_eq!(failure.status_code, 502);
}

#[test]
fn cancelled_stream_is_not_reclassified_as_transport_retry() {
    let failure = build_stream_failure_from_execution_error(&ExecutionError {
        kind: ExecutionErrorKind::Cancelled,
        phase: ExecutionPhase::StreamRead,
        message: "downstream cancelled".to_string(),
        upstream_status: None,
        retryable: true,
        failover_recommended: true,
    });

    assert!(!failure.transport_error);
}

#[test]
fn execution_error_details_are_not_projected_to_stream_clients() {
    let secret = "Bearer stream-secret https://user:password@example.test/private";
    let failure = build_stream_failure_from_execution_error(&ExecutionError {
        kind: ExecutionErrorKind::ProtocolError,
        phase: ExecutionPhase::StreamRead,
        message: secret.to_string(),
        upstream_status: None,
        retryable: true,
        failover_recommended: true,
    });

    assert_eq!(failure.error_message, "Upstream response stream failed");
    let client_body = failure
        .to_json_string()
        .expect("stream failure should serialize");
    assert!(!client_body.contains(secret));
    assert!(!client_body.contains("stream-secret"));
}

#[test]
fn upstream_execution_error_keeps_only_http_status_diagnostics() {
    let secret = "authorization=Bearer upstream-secret";
    let failure = build_stream_failure_from_execution_error(&ExecutionError {
        kind: ExecutionErrorKind::Upstream4xx,
        phase: ExecutionPhase::FirstByte,
        message: secret.to_string(),
        upstream_status: Some(429),
        retryable: true,
        failover_recommended: true,
    });

    assert_eq!(failure.error_message, "Upstream request returned HTTP 429");
    assert!(!failure
        .to_json_string()
        .expect("stream failure should serialize")
        .contains(secret));
}

#[test]
fn internal_stream_failure_details_are_replaced_with_stable_text() {
    let secret = "failed near /Users/admin/.config with token=stream-secret";
    let failure =
        build_stream_failure_report("execution_runtime_stream_rewrite_error", secret, 502);

    assert_eq!(
        failure.error_message,
        "Execution runtime stream processing failed"
    );
    assert!(!failure
        .to_json_string()
        .expect("stream failure should serialize")
        .contains(secret));
}

#[test]
fn midstream_failure_trace_uses_terminal_error_instead_of_buffered_sse() {
    let provider_buffered_body = concat!(
            "event: response.created\n",
            "data: {\"type\":\"response.created\",\"response\":{\"instructions\":\"AGENTS.md secret prompt\",\"tools\":[{\"name\":\"update_plan\"}]}}\n\n",
            "event: response.failed\n",
            "data: {\"type\":\"response.failed\",\"response\":{\"status\":\"failed\",\"error\":{\"type\":\"invalid_request\",\"message\":\"This content was flagged for possible cybersecurity risk.\",\"code\":\"cyber_policy_violation\",\"param\":\"input\",\"details\":{\"policy_category\":\"cybersecurity\",\"appeal_allowed\":true}}}}\n\n",
        )
        .as_bytes();
    let terminal_error =
        crate::execution::serving::api::extract_provider_private_stream_error_body(
            None,
            provider_buffered_body,
        )
        .expect("raw upstream SSE should expose its terminal provider error JSON");
    let failure = build_stream_failure_from_provider_error_body(400, &terminal_error);

    let payload = build_stream_failure_sync_payload(
        "trace-cyber-policy",
        "openai_responses_sync_error".to_string(),
        Some(json!({"request_id": "request-cyber-policy"})),
        BTreeMap::from([
            ("Content-Encoding".to_string(), "gzip".to_string()),
            ("Content-Length".to_string(), "4096".to_string()),
            ("Content-Type".to_string(), "text/event-stream".to_string()),
            (
                "x-request-id".to_string(),
                "req_usage-cyber-risk-demo".to_string(),
            ),
        ]),
        None,
        provider_buffered_body,
        failure,
    );

    let trace_body = payload
        .report_context
        .as_ref()
        .and_then(|context| context.pointer("/upstream_response/body"))
        .expect("candidate trace should include the terminal error body");
    assert_eq!(
        trace_body,
        payload.body_json.as_ref().expect("usage error body")
    );
    assert_eq!(trace_body, &terminal_error);
    assert_eq!(trace_body["error"]["type"], json!("invalid_request"));
    assert_eq!(
        trace_body["error"]["message"],
        json!("This content was flagged for possible cybersecurity risk.")
    );
    assert_eq!(trace_body["error"]["code"], json!("cyber_policy_violation"));
    assert_eq!(trace_body["error"]["param"], json!("input"));
    assert_eq!(
        trace_body["error"]["details"],
        json!({
            "policy_category": "cybersecurity",
            "appeal_allowed": true
        })
    );
    assert_eq!(
        payload
            .report_context
            .as_ref()
            .and_then(|context| context.pointer("/upstream_response/headers/content-type")),
        Some(&json!("application/json"))
    );
    assert_eq!(
        payload
            .report_context
            .as_ref()
            .and_then(|context| context.pointer("/upstream_response/headers/x-request-id")),
        Some(&json!("req_usage-cyber-risk-demo"))
    );
    assert_eq!(
        payload
            .report_context
            .as_ref()
            .and_then(|context| context.pointer("/provider_response_headers/content-type")),
        Some(&json!("application/json"))
    );
    assert_eq!(
        payload
            .report_context
            .as_ref()
            .and_then(|context| context.pointer("/client_response_headers/content-type")),
        Some(&json!("application/json"))
    );
    let trace_headers = payload
        .report_context
        .as_ref()
        .and_then(|context| context.pointer("/upstream_response/headers"))
        .and_then(serde_json::Value::as_object)
        .expect("candidate trace should include terminal JSON headers");
    assert!(!trace_headers
        .keys()
        .any(|name| name.eq_ignore_ascii_case("content-encoding")));
    assert!(!trace_headers
        .keys()
        .any(|name| name.eq_ignore_ascii_case("content-length")));
    assert_eq!(
        payload.headers.get("content-type").map(String::as_str),
        Some("application/json")
    );
    assert!(!payload
        .headers
        .keys()
        .any(|name| name.eq_ignore_ascii_case("content-encoding")));
    assert!(!payload
        .headers
        .keys()
        .any(|name| name.eq_ignore_ascii_case("content-length")));
    assert_eq!(
        payload
            .client_body_json
            .as_ref()
            .and_then(|body| body.pointer("/error/message")),
        Some(&json!(
            "This content was flagged for possible cybersecurity risk."
        ))
    );
    assert_eq!(
        payload
            .client_body_json
            .as_ref()
            .and_then(|body| body.pointer("/error/code")),
        Some(&json!(400))
    );
    assert_ne!(payload.client_body_json.as_ref(), Some(&terminal_error));
    assert!(!trace_body.to_string().contains("AGENTS.md secret prompt"));

    let raw_capture = payload
        .body_base64
        .as_deref()
        .and_then(|body| base64::engine::general_purpose::STANDARD.decode(body).ok())
        .expect("raw provider stream should remain available for usage auditing");
    assert_eq!(raw_capture, provider_buffered_body);
    assert!(String::from_utf8_lossy(&raw_capture).contains("AGENTS.md secret prompt"));
}
