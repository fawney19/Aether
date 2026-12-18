use super::{
    apply_admin_fixed_provider_endpoint_template_overrides, fixed_provider_endpoint_metadata,
    reconcile_fixed_provider_endpoint,
};
use aether_data_contracts::repository::provider_catalog::{
    StoredProviderCatalogEndpoint, StoredProviderCatalogProvider,
};
use aether_provider_transport::provider_types::fixed_provider_template;

fn sample_codex_provider() -> StoredProviderCatalogProvider {
    StoredProviderCatalogProvider::new(
        "provider-codex".to_string(),
        "Codex".to_string(),
        None,
        "codex".to_string(),
    )
    .expect("provider should build")
}

fn sample_codex_endpoint(base_url: &str) -> StoredProviderCatalogEndpoint {
    StoredProviderCatalogEndpoint::new(
        "endpoint-codex-responses".to_string(),
        "provider-codex".to_string(),
        "openai:responses".to_string(),
        Some("openai".to_string()),
        Some("responses".to_string()),
        true,
    )
    .expect("endpoint should build")
    .with_transport_fields(
        base_url.to_string(),
        None,
        None,
        Some(2),
        None,
        None,
        None,
        None,
    )
    .expect("endpoint transport should build")
}

#[test]
fn fixed_provider_endpoint_reconcile_preserves_base_url_override() {
    let provider = sample_codex_provider();
    let template = fixed_provider_template("codex").expect("codex template should exist");
    let endpoint_template = template
        .endpoints
        .iter()
        .find(|endpoint| endpoint.api_format == "openai:responses")
        .expect("responses endpoint template should exist");

    let existing = sample_codex_endpoint("https://chatgpt.com/backend-api/codex");
    let mut updated = existing.clone();
    updated.base_url = "http://127.0.0.1:18181/v1".to_string();
    apply_admin_fixed_provider_endpoint_template_overrides(&provider, &existing, &mut updated)
        .expect("override metadata should apply");

    let metadata =
        fixed_provider_endpoint_metadata(&updated).expect("fixed provider metadata should exist");
    assert!(metadata.overrides.contains("base_url"));

    let reconciled =
        reconcile_fixed_provider_endpoint(&provider, &updated, template, endpoint_template)
            .expect("endpoint should reconcile");
    assert_eq!(reconciled.base_url, "http://127.0.0.1:18181/v1");
}

#[test]
fn fixed_provider_endpoint_reconcile_adopts_existing_customization() {
    let provider = sample_codex_provider();
    let template = fixed_provider_template("codex").expect("codex template should exist");
    let endpoint_template = template
        .endpoints
        .iter()
        .find(|endpoint| endpoint.api_format == "openai:responses")
        .expect("responses endpoint template should exist");

    let mut existing = sample_codex_endpoint("http://127.0.0.1:18181/backend-api/codex");
    existing.is_active = false;
    existing.max_retries = Some(9);
    existing.proxy = Some(serde_json::json!({"url": "http://proxy.internal:8080"}));
    existing.config = Some(serde_json::json!({
        "upstream_stream_policy": "force_non_stream",
        "custom_transport_option": true
    }));

    let reconciled =
        reconcile_fixed_provider_endpoint(&provider, &existing, template, endpoint_template)
            .expect("endpoint should reconcile");
    assert_eq!(
        reconciled.base_url,
        "http://127.0.0.1:18181/backend-api/codex"
    );
    assert!(!reconciled.is_active);
    assert_eq!(reconciled.max_retries, Some(9));
    assert_eq!(
        reconciled.proxy,
        Some(serde_json::json!({"url": "http://proxy.internal:8080"}))
    );
    assert_eq!(
        reconciled
            .config
            .as_ref()
            .and_then(|value| value.get("upstream_stream_policy")),
        Some(&serde_json::json!("force_non_stream"))
    );
    assert_eq!(
        reconciled
            .config
            .as_ref()
            .and_then(|value| value.get("custom_transport_option")),
        Some(&serde_json::json!(true))
    );
    let metadata = fixed_provider_endpoint_metadata(&reconciled)
        .expect("fixed provider metadata should exist");
    for key in [
        "base_url",
        "is_active",
        "max_retries",
        "proxy",
        "config.upstream_stream_policy",
    ] {
        assert!(metadata.overrides.contains(key), "missing override {key}");
    }

    let second =
        reconcile_fixed_provider_endpoint(&provider, &reconciled, template, endpoint_template)
            .expect("endpoint should reconcile idempotently");
    assert_eq!(second, reconciled);
}
