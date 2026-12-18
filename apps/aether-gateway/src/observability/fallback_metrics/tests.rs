use super::{GatewayFallbackMetricKind, GatewayFallbackMetrics, GatewayFallbackReason};
use crate::api::control::GatewayControlDecision;

fn sample_decision() -> GatewayControlDecision {
    GatewayControlDecision {
        public_path: "/v1/chat/completions".to_string(),
        public_query_string: None,
        route_class: Some("ai_public".to_string()),
        route_family: Some("openai".to_string()),
        route_kind: Some("chat".to_string()),
        client_surface: None,
        api_operation: None,
        gateway_credential_carrier: None,
        request_auth_channel: None,
        auth_endpoint_signature: None,
        execution_runtime_candidate: true,
        auth_context: None,
        admin_principal: None,
        local_auth_rejection: None,
        model_directive_policy: Default::default(),
    }
}

#[test]
fn records_and_renders_fallback_metric_samples() {
    let metrics = GatewayFallbackMetrics::default();
    let decision = sample_decision();

    metrics.record(
        GatewayFallbackMetricKind::DecisionRemote,
        Some(&decision),
        Some("openai_chat_sync"),
        None,
        GatewayFallbackReason::LocalDecisionMiss,
    );
    metrics.record(
        GatewayFallbackMetricKind::DecisionRemote,
        Some(&decision),
        Some("openai_chat_sync"),
        None,
        GatewayFallbackReason::LocalDecisionMiss,
    );

    let samples = metrics.metric_samples();
    assert_eq!(samples.len(), 1);
    let sample = &samples[0];
    assert_eq!(sample.name, "decision_remote_total");
    assert_eq!(sample.value, 2);
    assert!(sample
        .labels
        .iter()
        .any(|label| { label.key == "route_class" && label.value == "ai_public" }));
    assert!(sample
        .labels
        .iter()
        .any(|label| { label.key == "route_family" && label.value == "openai" }));
    assert!(sample
        .labels
        .iter()
        .any(|label| { label.key == "route_kind" && label.value == "chat" }));
    assert!(sample
        .labels
        .iter()
        .any(|label| { label.key == "plan_kind" && label.value == "openai_chat_sync" }));
    assert!(sample
        .labels
        .iter()
        .any(|label| { label.key == "execution_path" && label.value == "none" }));
    assert!(sample
        .labels
        .iter()
        .any(|label| { label.key == "reason" && label.value == "local_decision_miss" }));
}
