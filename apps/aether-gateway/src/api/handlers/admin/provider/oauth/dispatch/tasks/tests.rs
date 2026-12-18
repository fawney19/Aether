use super::{provider_oauth_import_task_matches_route, ProviderOAuthTaskRouteKind};
use serde_json::json;

#[test]
fn import_task_status_routes_are_bidirectionally_isolated() {
    let agent_payload = json!({ "import_kind": "agent_identity" });
    let batch_payload = json!({ "import_kind": "oauth_batch" });
    let cookie_payload = json!({ "import_kind": "cookie_authorize" });

    assert!(provider_oauth_import_task_matches_route(
        "agent-identity-task-1",
        &agent_payload,
        ProviderOAuthTaskRouteKind::AgentIdentity,
    ));
    assert!(!provider_oauth_import_task_matches_route(
        "agent-identity-task-1",
        &agent_payload,
        ProviderOAuthTaskRouteKind::BatchImport,
    ));
    assert!(provider_oauth_import_task_matches_route(
        "batch-task-1",
        &batch_payload,
        ProviderOAuthTaskRouteKind::BatchImport,
    ));
    assert!(!provider_oauth_import_task_matches_route(
        "batch-task-1",
        &batch_payload,
        ProviderOAuthTaskRouteKind::AgentIdentity,
    ));
    assert!(provider_oauth_import_task_matches_route(
        "claude-cookie-task-1",
        &cookie_payload,
        ProviderOAuthTaskRouteKind::CookieAuthorize,
    ));
    for route_kind in [
        ProviderOAuthTaskRouteKind::BatchImport,
        ProviderOAuthTaskRouteKind::AgentIdentity,
    ] {
        assert!(!provider_oauth_import_task_matches_route(
            "claude-cookie-task-1",
            &cookie_payload,
            route_kind,
        ));
    }
    for (task_id, payload) in [
        ("batch-task-1", &batch_payload),
        ("agent-identity-task-1", &agent_payload),
    ] {
        assert!(!provider_oauth_import_task_matches_route(
            task_id,
            payload,
            ProviderOAuthTaskRouteKind::CookieAuthorize,
        ));
    }
    assert!(!provider_oauth_import_task_matches_route(
        "claude-cookie-task-1",
        &batch_payload,
        ProviderOAuthTaskRouteKind::CookieAuthorize,
    ));
    assert!(provider_oauth_import_task_matches_route(
        "legacy-batch-task",
        &json!({}),
        ProviderOAuthTaskRouteKind::BatchImport,
    ));
}
