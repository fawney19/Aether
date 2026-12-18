use super::*;

#[test]
fn realtime_planning_requires_the_explicit_realtime_route() {
    let request = http::Request::builder()
        .method(Method::GET)
        .uri("/v1/realtime?model=gpt-realtime")
        .body(())
        .unwrap();
    let (parts, _) = request.into_parts();
    let decision = GatewayControlDecision {
        public_path: "/v1/realtime".to_string(),
        public_query_string: Some("model=gpt-realtime".to_string()),
        route_class: Some("ai_public".to_string()),
        route_family: Some("openai".to_string()),
        route_kind: Some("realtime".to_string()),
        client_surface: None,
        api_operation: None,
        gateway_credential_carrier: None,
        request_auth_channel: None,
        auth_context: None,
        admin_principal: None,
        auth_endpoint_signature: None,
        execution_runtime_candidate: true,
        local_auth_rejection: None,
        model_directive_policy: Default::default(),
    };

    assert_eq!(
        crate::execution::serving::resolve_execution_runtime_stream_plan_kind_with_client_surface(
            decision.route_class.as_deref(),
            decision.route_family.as_deref(),
            decision.route_kind.as_deref(),
            decision.client_surface,
            decision.request_auth_channel.as_deref(),
            &parts.method,
            parts.uri.path(),
        ),
        Some(crate::execution::serving::OPENAI_REALTIME_STREAM_PLAN_KIND)
    );
}
