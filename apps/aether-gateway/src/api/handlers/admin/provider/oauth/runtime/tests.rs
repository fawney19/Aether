use super::{
    provider_oauth_maintenance_endpoint_for_provider, provider_oauth_runtime_endpoint_for_provider,
};
use aether_data_contracts::repository::provider_catalog::StoredProviderCatalogEndpoint;

fn endpoint(id: &str, api_format: &str, is_active: bool) -> StoredProviderCatalogEndpoint {
    StoredProviderCatalogEndpoint::new(
        id.to_string(),
        "provider-1".to_string(),
        api_format.to_string(),
        None,
        None,
        is_active,
    )
    .expect("endpoint should build")
}

#[test]
fn vertex_oauth_runtime_never_falls_back_to_retired_claude_endpoint() {
    let endpoints = vec![endpoint("claude", "claude:messages", true)];

    assert!(provider_oauth_runtime_endpoint_for_provider("vertex_ai", &endpoints).is_none());
    assert!(provider_oauth_maintenance_endpoint_for_provider("vertex_ai", &endpoints).is_none());

    let endpoints = vec![
        endpoint("claude", "claude:messages", true),
        endpoint("gemini", "gemini:generate_content", true),
    ];
    assert_eq!(
        provider_oauth_runtime_endpoint_for_provider("vertex_ai", &endpoints)
            .map(|endpoint| endpoint.id),
        Some("gemini".to_string())
    );
}
