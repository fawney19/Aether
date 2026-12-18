use super::sanitize_upstream_path_and_query;
use crate::api::control::GatewayControlDecision;
use crate::identity::GatewayControlAuthContext;

fn authenticated_ai_decision(route_family: &str, path_and_query: &str) -> GatewayControlDecision {
    let (path, query) = path_and_query
        .split_once('?')
        .map_or((path_and_query, None), |(path, query)| (path, Some(query)));
    let mut decision = GatewayControlDecision::synthetic(
        path,
        Some("ai_public".to_string()),
        Some(route_family.to_string()),
        Some("chat".to_string()),
        Some(format!("{route_family}:chat")),
    );
    decision.public_query_string = query.map(str::to_string);
    decision.auth_context = Some(GatewayControlAuthContext {
        user_id: "user-1".to_string(),
        api_key_id: "key-1".to_string(),
        username: None,
        api_key_name: None,
        balance_remaining: None,
        access_allowed: true,
        user_rate_limit: None,
        api_key_rate_limit: None,
        api_key_is_standalone: false,
        admin_bypass_limits: false,
        local_rejection: None,
        allowed_models: None,
        ip_rules: None,
        verified_api_key_hash: None,
    });
    decision
}

#[test]
fn authenticated_ai_routes_strip_query_api_keys_across_formats() {
    for route_family in ["openai", "claude", "gemini"] {
        let decision = authenticated_ai_decision(
            route_family,
            "/v1/chat/completions?key=client-secret&stream=true",
        );
        assert_eq!(
            sanitize_upstream_path_and_query(
                Some(&decision),
                "/v1/chat/completions?key=client-secret&stream=true",
            ),
            "/v1/chat/completions?stream=true"
        );
    }
}

#[test]
fn unauthenticated_routes_preserve_query_parameters() {
    assert_eq!(
        sanitize_upstream_path_and_query(None, "/v1/chat/completions?key=passthrough"),
        "/v1/chat/completions?key=passthrough"
    );
}

#[test]
fn manual_cleanup_route_requires_buffered_body() {
    use crate::api::control::GatewayPublicRequestContext;
    let mut decision = GatewayControlDecision::synthetic(
        "/api/admin/system/cleanup/usage/manual",
        Some("admin_proxy".to_string()),
        Some("system_manage".to_string()),
        Some("cleanup_usage_manual".to_string()),
        Some("system_manage:cleanup_usage_manual".to_string()),
    );
    decision.route_class = Some("admin_proxy".to_string());
    let uri: http::Uri = "/api/admin/system/cleanup/usage/manual".parse().unwrap();
    let headers = http::HeaderMap::new();
    let context = GatewayPublicRequestContext::from_request_parts(
        "trace-manual-cleanup",
        &http::Method::POST,
        &uri,
        &headers,
        Some(decision),
    );
    assert!(super::admin_proxy_local_requires_buffered_body(&context));
}
