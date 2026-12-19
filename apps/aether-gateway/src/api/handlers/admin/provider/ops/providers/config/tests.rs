use super::{admin_provider_ops_credential_snapshot, open_provider_ops_credential};
use crate::api::handlers::admin::request::AdminAppState;
use crate::data::GatewayDataState;
use crate::AppState;
use aether_crypto::{
    decrypt_python_fernet_ciphertext, encrypt_python_fernet_plaintext,
    looks_like_python_fernet_ciphertext, DEVELOPMENT_ENCRYPTION_KEY,
};
use aether_data_contracts::repository::provider_catalog::{
    ProviderCatalogReadRepository, StoredProviderCatalogProvider,
};
use aether_data_runtime::repository::provider_catalog::InMemoryProviderCatalogReadRepository;
use serde_json::json;
use std::sync::Arc;

const TEST_PROVIDER_ID: &str = "provider-ops-secret-test";
const TEST_API_KEY: &str = "legacy-provider-ops-api-key";

fn provider_with_api_key(api_key: &str) -> StoredProviderCatalogProvider {
    StoredProviderCatalogProvider::new(
        TEST_PROVIDER_ID.to_string(),
        "Provider Ops Secret Test".to_string(),
        None,
        "openai".to_string(),
    )
    .expect("provider should build")
    .with_transport_fields(
        true,
        false,
        false,
        None,
        None,
        None,
        None,
        None,
        Some(json!({
            "provider_ops": {
                "architecture_id": "generic_api",
                "base_url": "https://provider.example.com",
                "connector": {
                    "auth_type": "api_key",
                    "config": {},
                    "credentials": {
                        "api_key": api_key,
                        "account_id": "account-1"
                    }
                },
                "actions": {},
                "schedule": {}
            }
        })),
    )
}

fn state_with_provider(
    provider: StoredProviderCatalogProvider,
) -> (AppState, Arc<InMemoryProviderCatalogReadRepository>) {
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider],
        Vec::new(),
        Vec::new(),
    ));
    let state = AppState::new()
        .expect("gateway state should build")
        .with_data_state_for_tests(
            GatewayDataState::with_provider_catalog_repository_for_tests(repository.clone())
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );
    (state, repository)
}

async fn stored_provider(
    repository: &InMemoryProviderCatalogReadRepository,
) -> StoredProviderCatalogProvider {
    repository
        .list_providers_by_ids(&[TEST_PROVIDER_ID.to_string()])
        .await
        .expect("provider should read")
        .into_iter()
        .next()
        .expect("provider should exist")
}

#[tokio::test]
async fn provider_ops_first_save_does_not_require_an_existing_binding() {
    let mut provider = StoredProviderCatalogProvider::new(
        TEST_PROVIDER_ID.to_string(),
        "Local provider".to_string(),
        Some("https://local.example.test".to_string()),
        "custom".to_string(),
    )
    .expect("provider should build");
    let (state, _) = state_with_provider(provider.clone());
    let admin_state = AdminAppState::new(&state);
    let request = || {
        serde_json::from_value(json!({
            "architecture_id": "generic_api",
            "connector": { "auth_type": "api_key", "credentials": {"api_key": TEST_API_KEY} }
        }))
        .expect("request should parse")
    };

    for current in [None, Some(json!({"other": true}))] {
        provider.config = current;
        let saved =
            super::build_admin_provider_ops_saved_config_value(&admin_state, &provider, request())
                .await
                .expect("new provider can save its first configuration");
        assert_eq!(saved.provider.config, provider.config);
        assert!(!saved.provider_ops_config.to_string().contains(TEST_API_KEY));
        let mut persisted = saved.provider;
        persisted.config = Some(json!({"provider_ops": saved.provider_ops_config}));
        let snapshot = admin_provider_ops_credential_snapshot(&admin_state, &persisted)
            .await
            .expect("stored configuration should read back");
        assert_eq!(snapshot.credentials["api_key"], TEST_API_KEY);
        assert_eq!(
            snapshot
                .binding
                .destination
                .base_url()
                .trim_end_matches('/'),
            "https://local.example.test"
        );
    }
    provider.config = Some(json!({"provider_ops": "invalid"}));
    assert!(
        super::build_admin_provider_ops_saved_config_value(&admin_state, &provider, request())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn legacy_provider_ops_credentials_are_lazily_migrated() {
    let provider = provider_with_api_key(TEST_API_KEY);
    let (state, repository) = state_with_provider(provider.clone());
    let admin_state = AdminAppState::new(&state);

    let snapshot = admin_provider_ops_credential_snapshot(&admin_state, &provider)
        .await
        .expect("legacy Provider Ops credential should migrate");
    assert_eq!(snapshot.credentials["api_key"], TEST_API_KEY);
    assert_eq!(snapshot.credentials["account_id"], "account-1");

    let stored = stored_provider(repository.as_ref()).await;
    let ciphertext = stored
        .config
        .as_ref()
        .and_then(|config| config.pointer("/provider_ops/connector/credentials/api_key"))
        .and_then(serde_json::Value::as_str)
        .expect("stored API key should exist");
    assert_ne!(ciphertext, TEST_API_KEY);
    // New migrations use a binding-aware runtime-secret envelope.  Keep
    // the legacy Fernet assertion below only for the tamper fixture; a
    // migrated value must no longer be treated as an unbound Fernet blob.
    assert!(ciphertext.starts_with("aether-provider-ops-credential-v2:"));
    assert_eq!(
        open_provider_ops_credential(&state, &snapshot.binding, "api_key", ciphertext)
            .expect("migrated Provider Ops API key should decrypt")
            .plaintext,
        TEST_API_KEY
    );
}

#[tokio::test]
async fn tampered_provider_ops_ciphertext_fails_closed() {
    let mut tampered = encrypt_python_fernet_plaintext(DEVELOPMENT_ENCRYPTION_KEY, TEST_API_KEY)
        .expect("Provider Ops API key should encrypt");
    tampered.replace_range(tampered.len() - 2.., "AA");
    assert!(looks_like_python_fernet_ciphertext(&tampered));
    let provider = provider_with_api_key(&tampered);
    let (state, repository) = state_with_provider(provider.clone());
    let admin_state = AdminAppState::new(&state);

    let error = admin_provider_ops_credential_snapshot(&admin_state, &provider)
        .await
        .expect_err("tampered Provider Ops ciphertext must not be used as plaintext");
    assert!(format!("{error:?}").contains("无法解密"));

    let stored = stored_provider(repository.as_ref()).await;
    assert_eq!(
        stored
            .config
            .as_ref()
            .and_then(|config| { config.pointer("/provider_ops/connector/credentials/api_key") })
            .and_then(serde_json::Value::as_str),
        Some(tampered.as_str())
    );
}
