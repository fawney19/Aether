use std::sync::Arc;

use aether_crypto::{encrypt_python_fernet_plaintext, DEVELOPMENT_ENCRYPTION_KEY};
use aether_data_contracts::repository::provider_catalog::{
    ProviderCatalogKeyCredentialsCasUpdate, ProviderCatalogReadRepository,
    ProviderCatalogWriteRepository, StoredProviderCatalogKey, StoredProviderCatalogProvider,
};
use aether_data_runtime::repository::provider_catalog::InMemoryProviderCatalogReadRepository;

use crate::{data::GatewayDataState, AppState};

fn sample_provider(id: &str) -> StoredProviderCatalogProvider {
    StoredProviderCatalogProvider::new(
        id.to_string(),
        format!("Provider {id}"),
        Some("https://example.test".to_string()),
        "openai".to_string(),
    )
    .expect("provider should build")
}

fn sample_key(
    id: &str,
    provider_id: &str,
    encrypted_api_key: Option<String>,
    encrypted_auth_config: Option<String>,
) -> StoredProviderCatalogKey {
    StoredProviderCatalogKey::new(
        id.to_string(),
        provider_id.to_string(),
        format!("Key {id}"),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should build")
    .with_transport_fields(
        None,
        encrypted_api_key,
        encrypted_auth_config,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("key transport should build")
}

fn state_with_repository(repository: Arc<InMemoryProviderCatalogReadRepository>) -> AppState {
    AppState::new()
        .expect("test state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_provider_catalog_repository_for_tests(repository)
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        )
}

#[tokio::test]
async fn app_state_reads_redacted_key_summaries_without_opening_credentials() {
    for (api_key, auth_config) in [
        (Some("summary"), None),
        (None, Some("{}")),
        (Some("summary"), Some("{}")),
    ] {
        let health = serde_json::json!({"openai:chat": {"health_score": 0.75}});
        let key = sample_key(
            "key-1",
            "provider-1",
            api_key.map(ToOwned::to_owned),
            auth_config.map(ToOwned::to_owned),
        )
        .with_health_fields(Some(health.clone()), None);
        let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
            vec![sample_provider("provider-1")],
            Vec::new(),
            vec![key],
        ));
        let state = AppState::new()
            .expect("test state should build")
            .with_data_state_for_tests(
                GatewayDataState::with_provider_catalog_reader_for_tests(repository)
                    .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
            );
        let provider_ids = ["provider-1".to_string()];

        let summaries = state
            .list_provider_catalog_key_summaries_by_provider_ids(&provider_ids)
            .await
            .expect("redacted summaries should not require credential authentication");

        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].health_by_format.as_ref(), Some(&health));
        assert_eq!(summaries[0].encrypted_api_key.as_deref(), api_key);
        assert_eq!(summaries[0].encrypted_auth_config.as_deref(), auth_config);
        assert!(state
            .list_provider_catalog_keys_by_provider_ids(&provider_ids)
            .await
            .is_err());
    }
}

#[tokio::test]
async fn app_state_migrates_both_legacy_fields_with_one_exact_cas() {
    let legacy_api = encrypt_python_fernet_plaintext(DEVELOPMENT_ENCRYPTION_KEY, "legacy-api-key")
        .expect("legacy API key should encrypt");
    let legacy_auth = encrypt_python_fernet_plaintext(
        DEVELOPMENT_ENCRYPTION_KEY,
        r#"{"refresh_token":"legacy-refresh"}"#,
    )
    .expect("legacy auth config should encrypt");
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_provider("provider-1")],
        Vec::new(),
        vec![sample_key(
            "key-1",
            "provider-1",
            Some(legacy_api),
            Some(legacy_auth),
        )],
    ));
    let state = state_with_repository(Arc::clone(&repository));

    let opened = state
        .list_provider_catalog_keys_by_ids(&["key-1".to_string()])
        .await
        .expect("legacy key should migrate")
        .into_iter()
        .next()
        .expect("key should exist");
    assert_eq!(
        state
            .decrypt_provider_catalog_key_api_key(&opened)
            .expect("API key should open")
            .as_deref(),
        Some("legacy-api-key")
    );
    assert_eq!(
        state
            .decrypt_provider_catalog_key_auth_config(&opened)
            .expect("auth config should open")
            .as_deref(),
        Some(r#"{"refresh_token":"legacy-refresh"}"#)
    );

    let stored = repository
        .list_keys_by_ids(&["key-1".to_string()])
        .await
        .expect("stored key should read")
        .into_iter()
        .next()
        .expect("stored key should exist");
    assert!(stored
        .encrypted_api_key
        .as_deref()
        .is_some_and(|value| value.starts_with("aether-provider-catalog-credential-v2:")));
    assert!(stored
        .encrypted_auth_config
        .as_deref()
        .is_some_and(|value| value.starts_with("aether-provider-catalog-credential-v2:")));
}

#[tokio::test]
async fn app_state_rejects_ciphertext_copied_to_another_key() {
    let empty_repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_provider("provider-1")],
        Vec::new(),
        Vec::new(),
    ));
    let bootstrap = state_with_repository(Arc::clone(&empty_repository));
    let copied = bootstrap
        .seal_provider_catalog_key_api_key("provider-1", "key-1", "secret")
        .expect("credential should seal");
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![sample_provider("provider-1")],
        Vec::new(),
        vec![sample_key("key-2", "provider-1", Some(copied), None)],
    ));
    let state = state_with_repository(repository);

    assert!(state
        .list_provider_catalog_keys_by_ids(&["key-2".to_string()])
        .await
        .is_err());
}

#[tokio::test]
async fn credential_cas_fences_provider_and_both_ciphertexts() {
    let repository = InMemoryProviderCatalogReadRepository::seed(
        vec![sample_provider("provider-1"), sample_provider("provider-2")],
        Vec::new(),
        vec![sample_key(
            "key-1",
            "provider-2",
            Some("api-before".to_string()),
            Some("auth-before".to_string()),
        )],
    );
    let update = ProviderCatalogKeyCredentialsCasUpdate {
        key_id: "key-1".to_string(),
        expected_provider_id: "provider-1".to_string(),
        expected_encrypted_api_key: Some("api-before".to_string()),
        expected_encrypted_auth_config: Some("auth-before".to_string()),
        encrypted_api_key: Some("api-after".to_string()),
        encrypted_auth_config: Some("auth-after".to_string()),
    };

    assert!(!repository
        .compare_and_swap_key_credentials(&update)
        .await
        .expect("provider-fenced CAS should execute"));
    let stored = repository
        .list_keys_by_ids(&["key-1".to_string()])
        .await
        .expect("key should read")
        .into_iter()
        .next()
        .expect("key should exist");
    assert_eq!(stored.encrypted_api_key.as_deref(), Some("api-before"));
    assert_eq!(stored.encrypted_auth_config.as_deref(), Some("auth-before"));
}
