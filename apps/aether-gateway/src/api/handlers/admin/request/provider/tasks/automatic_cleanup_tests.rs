use super::{
    build_model_sync_failure_payload, provider_requires_credential_cas_cleanup, AdminAppState,
};
use crate::api::handlers::shared::{
    seal_provider_catalog_credential, ProviderCatalogCredentialField,
};
use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;
use aether_data_contracts::repository::provider_catalog::{
    ProviderCatalogReadRepository, StoredProviderCatalogKey, StoredProviderCatalogProvider,
};
use aether_data_runtime::repository::provider_catalog::InMemoryProviderCatalogReadRepository;
use std::sync::Arc;

fn provider(provider_type: &str) -> StoredProviderCatalogProvider {
    StoredProviderCatalogProvider::new(
        format!("provider-{provider_type}"),
        provider_type.to_string(),
        None,
        provider_type.to_string(),
    )
    .expect("provider should build")
}

#[test]
fn codex_automatic_cleanup_uses_credential_cas() {
    assert!(provider_requires_credential_cas_cleanup(&provider("codex")));
    assert!(provider_requires_credential_cas_cleanup(&provider("CoDeX")));
    assert!(!provider_requires_credential_cas_cleanup(&provider("kiro")));
}

#[test]
fn model_sync_failure_payload_does_not_accept_internal_error_details() {
    assert_eq!(
        build_model_sync_failure_payload(3),
        serde_json::json!({
            "requested": 3,
            "attempted": 0,
            "succeeded": 0,
            "failed": 3,
            "skipped": 0,
            "error": "Model synchronization failed",
        })
    );
}

#[tokio::test]
async fn cleanup_removes_existing_hard_invalid_codex_key() {
    let provider = provider("codex");
    let credential_state = crate::AppState::new()
        .expect("credential state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::disabled()
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );
    let key_id = "key-codex-invalid";
    let encrypted_api_key = seal_provider_catalog_credential(
        &credential_state,
        &provider.id,
        key_id,
        ProviderCatalogCredentialField::ApiKey,
        "test-api-key",
    )
    .expect("api key should seal");
    let encrypted_auth_config = seal_provider_catalog_credential(
        &credential_state,
        &provider.id,
        key_id,
        ProviderCatalogCredentialField::AuthConfig,
        r#"{"provider_type":"codex"}"#,
    )
    .expect("auth config should seal");
    let mut key = StoredProviderCatalogKey::new(
        key_id.to_string(),
        provider.id.clone(),
        "Invalid Codex OAuth".to_string(),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should build")
    .with_transport_fields(
        None,
        encrypted_api_key,
        Some(encrypted_auth_config),
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("key transport should build");
    key.oauth_invalid_at_unix_secs = Some(1);
    key.oauth_invalid_reason = Some(
            "[OAUTH_EXPIRED] Your authentication token has been invalidated. Please try signing in again."
                .to_string(),
        );
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider.clone()],
        vec![],
        vec![key],
    ));
    let state = crate::AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::with_provider_catalog_repository_for_tests(
                repository.clone(),
            )
            .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );
    let admin_state = AdminAppState::new(&state);

    let affected = admin_state
        .cleanup_known_banned_provider_catalog_keys(&provider)
        .await
        .expect("cleanup should succeed");

    assert_eq!(affected, 1);
    assert!(repository
        .list_keys_by_ids(&["key-codex-invalid".to_string()])
        .await
        .expect("keys should read")
        .is_empty());
}
