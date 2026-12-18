use super::*;
use std::collections::BTreeMap;

fn sync_payload(status: u16) -> GatewaySyncReportRequest {
    GatewaySyncReportRequest {
        trace_id: "t".into(),
        report_kind: "openai_chat_sync_success".into(),
        report_context: None,
        status_code: status,
        headers: BTreeMap::new(),
        body_json: None,
        client_body_json: None,
        body_base64: None,
        telemetry: None,
    }
}

#[test]
fn analytics_failure_preserves_upstream_auth_and_throttling_as_service_failures() {
    for status in [401, 429] {
        let context = json!({"error_flow": {"source": "upstream_response", "status_code": status}});
        let result = sync_analytics_context(Some(&context), &sync_payload(status)).unwrap();
        assert_eq!(result["analytics_failure"]["origin"], "upstream");
        assert_eq!(result["analytics_failure"]["schema_version"], 1);
        let unknown = sync_analytics_context(Some(&json!({})), &sync_payload(status)).unwrap();
        assert!(unknown.get("analytics_failure").is_none());
    }
}

#[test]
fn analytics_failure_successful_retry_clears_previous_observations() {
    let context = json!({"request_id": "keep", "analytics_failure": {"origin": "upstream"}, "error_flow": {"source": "upstream_response"}, "transport_error": true});
    let result = sync_analytics_context(Some(&context), &sync_payload(200)).unwrap();
    assert_eq!(result["request_id"], "keep");
    assert!(result.get("analytics_failure").is_none());
    assert!(result.get("transport_error").is_none());
}

#[test]
fn analytics_failure_transport_uses_observation_and_not_public_error_text() {
    let context = json!({"transport_error": true, "error_flow": {"source": "upstream_response"}});
    let result = sync_analytics_context(Some(&context), &sync_payload(502)).unwrap();
    assert_eq!(result["analytics_failure"]["origin"], "transport");
    assert_eq!(
        result["analytics_failure"]["reason"],
        "upstream_transport_error"
    );
}

#[test]
fn analytics_failure_gateway_admission_is_not_client_quota() {
    let error = crate::GatewayError::AdmissionTimeout {
        trace_id: "t".into(),
        gate: "upstream",
        queue_budget_ms: 20,
    };
    let result = gateway_error_analytics_context(None, &error).unwrap();
    assert_eq!(result["analytics_failure"]["origin"], "gateway");
    assert_eq!(result["analytics_failure"]["stage"], "admission");
}

#[test]
fn analytics_failure_structured_error_has_priority_over_http_diagnostic() {
    let context = json!({"error_flow": {"source": "upstream_response", "status_code": 502}});
    let error = aether_contracts::ExecutionError {
        kind: aether_contracts::ExecutionErrorKind::Internal,
        phase: aether_contracts::ExecutionPhase::Decode,
        message: "secret diagnostic".into(),
        upstream_status: None,
        retryable: false,
        failover_recommended: false,
    };
    let context = execution_error_analytics_context(Some(&context), &error).unwrap();
    let result = sync_analytics_context(Some(&context), &sync_payload(502)).unwrap();
    assert_eq!(result["analytics_failure"]["origin"], "gateway");
    assert_eq!(result["analytics_failure"]["stage"], "decode");
    assert!(!result.to_string().contains("secret diagnostic"));
}

#[test]
fn analytics_failure_downstream_disconnect_is_distinct_from_unclassified_cancellation() {
    let payload = GatewayStreamReportRequest {
        trace_id: "t".into(),
        report_kind: "openai_chat_stream_error".into(),
        report_context: None,
        status_code: 499,
        headers: BTreeMap::new(),
        provider_body_base64: None,
        provider_body_state: None,
        client_body_base64: None,
        client_body_state: None,
        terminal_summary: None,
        telemetry: None,
    };
    let result = stream_analytics_context(None, &payload, true).unwrap();
    assert_eq!(result["analytics_failure"]["origin"], "client");
    assert_eq!(
        result["analytics_failure"]["reason"],
        "downstream_disconnect"
    );
    let unknown = sync_analytics_context(None, &sync_payload(499)).unwrap();
    assert!(unknown.get("analytics_failure").is_none());
}
