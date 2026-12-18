use std::sync::Arc;

use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;
use aether_data_contracts::repository::provider_catalog::{
    ProviderCatalogReadRepository, StoredProviderCatalogEndpoint, StoredProviderCatalogKey,
    StoredProviderCatalogProvider,
};
use aether_data_runtime::repository::provider_catalog::InMemoryProviderCatalogReadRepository;
use serde_json::{json, Value};

use super::{
    catalog_proxy_secret_is_v2, open_catalog_proxy_secret_v2, seal_catalog_proxy_secret_v2,
    CatalogProxyScope, ENDPOINT_PROXY_PASSWORD_PURPOSE, PROVIDER_PROXY_PASSWORD_PURPOSE,
};
use crate::api::handlers::shared::seal_runtime_secret_payload;
use crate::data::GatewayDataState;
use crate::{AppState, GatewayError};

fn sample_provider(id: &str, proxy: Option<Value>) -> StoredProviderCatalogProvider {
    let mut provider = StoredProviderCatalogProvider::new(
        id.to_string(),
        format!("Provider {id}"),
        Some("https://example.test".to_string()),
        "openai".to_string(),
    )
    .expect("provider should build");
    provider.proxy = proxy;
    provider
}

fn sample_endpoint(proxy: Option<Value>) -> StoredProviderCatalogEndpoint {
    StoredProviderCatalogEndpoint::new(
        "endpoint-1".to_string(),
        "provider-1".to_string(),
        "openai:chat".to_string(),
        Some("openai".to_string()),
        Some("chat".to_string()),
        true,
    )
    .expect("endpoint should build")
    .with_transport_fields(
        "https://api.example.test/v1".to_string(),
        None,
        None,
        None,
        None,
        None,
        None,
        proxy,
    )
    .expect("endpoint transport should build")
}

fn sample_key(proxy: Option<Value>) -> StoredProviderCatalogKey {
    StoredProviderCatalogKey::new(
        "key-1".to_string(),
        "provider-1".to_string(),
        "Key 1".to_string(),
        "api_key".to_string(),
        None,
        true,
    )
    .expect("key should build")
    .with_transport_fields(
        None,
        None::<String>,
        None,
        None,
        None,
        None,
        None,
        proxy,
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

fn encryption_state() -> AppState {
    AppState::new()
        .expect("test state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled().with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        )
}

#[tokio::test]
async fn provider_proxy_credentials_are_sealed_before_repository_write() {
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        Vec::new(),
        Vec::new(),
        Vec::new(),
    ));
    let state = state_with_repository(Arc::clone(&repository));
    let provider = sample_provider(
        "provider-create",
        Some(json!({
            "url": "http://alice%40example.test:p%3Ass@proxy.example.test:8080",
            "enabled": true
        })),
    );

    let created = state
        .create_provider_catalog_provider(&provider, None)
        .await
        .expect("provider create should succeed")
        .expect("provider writer should exist");
    assert_eq!(
        created.proxy.as_ref().unwrap()["username"],
        "alice@example.test"
    );
    assert_eq!(created.proxy.as_ref().unwrap()["password"], "p:ss");
    assert_eq!(
        created.proxy.as_ref().unwrap()["url"],
        "http://proxy.example.test:8080/"
    );

    let stored = repository
        .list_providers_by_ids(&["provider-create".to_string()])
        .await
        .expect("stored provider should load")
        .pop()
        .expect("stored provider should exist");
    let serialized = serde_json::to_string(&stored.proxy).expect("proxy should serialize");
    assert!(!serialized.contains("alice@example.test"));
    assert!(!serialized.contains("p:ss"));
    let stored_proxy = stored.proxy.as_ref().expect("stored proxy should exist");
    assert!(stored_proxy["username"]
        .as_str()
        .is_some_and(catalog_proxy_secret_is_v2));
    assert!(stored_proxy["password"]
        .as_str()
        .is_some_and(catalog_proxy_secret_is_v2));
    assert_eq!(stored_proxy["url"], "http://proxy.example.test:8080/");
}

#[tokio::test]
async fn legacy_proxy_url_userinfo_is_migrated_with_field_level_cas() {
    let provider = sample_provider(
        "provider-legacy",
        Some(Value::String(
            "http://legacy-user:legacy-pass@proxy.example.test:8080".to_string(),
        )),
    );
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider],
        Vec::new(),
        Vec::new(),
    ));
    let state = state_with_repository(Arc::clone(&repository));

    let opened = state
        .list_provider_catalog_providers(false)
        .await
        .expect("legacy provider should migrate")
        .pop()
        .expect("legacy provider should exist");
    assert_eq!(opened.proxy.as_ref().unwrap()["username"], "legacy-user");
    assert_eq!(opened.proxy.as_ref().unwrap()["password"], "legacy-pass");

    let stored = repository
        .list_providers_by_ids(&["provider-legacy".to_string()])
        .await
        .expect("migrated provider should load")
        .pop()
        .expect("migrated provider should exist");
    let stored_proxy = stored.proxy.as_ref().expect("stored proxy should exist");
    assert_eq!(stored_proxy["url"], "http://proxy.example.test:8080/");
    assert!(stored_proxy["username"]
        .as_str()
        .is_some_and(catalog_proxy_secret_is_v2));
    assert!(stored_proxy["password"]
        .as_str()
        .is_some_and(catalog_proxy_secret_is_v2));
}

#[tokio::test]
async fn legacy_unbound_proxy_ciphertext_is_migrated_to_record_bound_v2_with_cas() {
    let encryptor = encryption_state();
    let legacy_password = seal_runtime_secret_payload(
        &encryptor,
        PROVIDER_PROXY_PASSWORD_PURPOSE,
        "legacy-unbound-password",
    )
    .expect("legacy password should seal");
    let provider = sample_provider(
        "provider-legacy-envelope",
        Some(json!({
            "url": "http://proxy.example.test:8080",
            "password": legacy_password
        })),
    );
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider],
        Vec::new(),
        Vec::new(),
    ));
    let state = state_with_repository(Arc::clone(&repository));

    let opened = state
        .list_provider_catalog_providers(false)
        .await
        .expect("legacy ciphertext should migrate")
        .pop()
        .expect("legacy provider should exist");
    assert_eq!(
        opened.proxy.as_ref().unwrap()["password"],
        "legacy-unbound-password"
    );

    let stored = repository
        .list_providers_by_ids(&["provider-legacy-envelope".to_string()])
        .await
        .expect("migrated provider should load")
        .pop()
        .expect("migrated provider should exist");
    let migrated = stored.proxy.as_ref().unwrap()["password"]
        .as_str()
        .expect("migrated password should be a string");
    assert!(catalog_proxy_secret_is_v2(migrated));
    assert_eq!(
        open_catalog_proxy_secret_v2(
            &state,
            CatalogProxyScope::Provider,
            "provider-legacy-envelope",
            "password",
            migrated,
        )
        .as_deref(),
        Some("legacy-unbound-password")
    );
}

#[tokio::test]
async fn record_bound_proxy_ciphertext_copied_to_another_record_fails_closed() {
    let state = encryption_state();
    let protected = state
        .protect_provider_catalog_provider(&sample_provider(
            "provider-source",
            Some(json!({
                "url": "http://proxy.example.test:8080",
                "username": "bound-user",
                "password": "bound-password"
            })),
        ))
        .expect("source proxy should seal");
    let copied = sample_provider("provider-target", protected.proxy.clone());

    let error = state
        .open_provider_catalog_provider(copied)
        .await
        .expect_err("cross-record ciphertext copy must fail closed");
    assert!(matches!(error, GatewayError::Internal(_)));
}

#[test]
fn provider_endpoint_and_key_proxy_credentials_use_distinct_purposes() {
    let state = encryption_state();
    let proxy = Some(json!({
        "url": "socks5h://proxy.example.test:1080",
        "username": "purpose-user",
        "password": "purpose-password"
    }));
    let provider = state
        .protect_provider_catalog_provider(&sample_provider("provider-1", proxy.clone()))
        .expect("provider proxy should seal");
    let endpoint = state
        .protect_provider_catalog_endpoint(&sample_endpoint(proxy.clone()))
        .expect("endpoint proxy should seal");
    let key = state
        .protect_provider_catalog_key(&sample_key(proxy))
        .expect("key proxy should seal");

    let provider_password = provider.proxy.as_ref().unwrap()["password"]
        .as_str()
        .unwrap();
    let endpoint_password = endpoint.proxy.as_ref().unwrap()["password"]
        .as_str()
        .unwrap();
    let key_password = key.proxy.as_ref().unwrap()["password"].as_str().unwrap();
    assert_eq!(
        open_catalog_proxy_secret_v2(
            &state,
            CatalogProxyScope::Provider,
            "provider-1",
            "password",
            provider_password,
        )
        .as_deref(),
        Some("purpose-password")
    );
    assert!(open_catalog_proxy_secret_v2(
        &state,
        CatalogProxyScope::Endpoint,
        "endpoint-1",
        "password",
        provider_password,
    )
    .is_none());
    assert_eq!(
        open_catalog_proxy_secret_v2(
            &state,
            CatalogProxyScope::Endpoint,
            "endpoint-1",
            "password",
            endpoint_password,
        )
        .as_deref(),
        Some("purpose-password")
    );
    assert_eq!(
        open_catalog_proxy_secret_v2(
            &state,
            CatalogProxyScope::Key,
            "key-1",
            "password",
            key_password,
        )
        .as_deref(),
        Some("purpose-password")
    );
}

#[tokio::test]
async fn proxy_url_string_uses_runtime_compatible_object_shape() {
    let state = encryption_state();
    let protected = state
        .protect_provider_catalog_provider(&sample_provider(
            "provider-string",
            Some(Value::String("http://proxy.example.test:8080".to_string())),
        ))
        .expect("proxy string should normalize");

    assert_eq!(
        protected.proxy,
        Some(json!({"url": "http://proxy.example.test:8080/"}))
    );

    let opened = state
        .open_provider_catalog_provider(sample_provider(
            "provider-legacy-string",
            Some(Value::String("http://proxy.example.test:8080".to_string())),
        ))
        .await
        .expect("credential-free legacy proxy string should open without a writer");
    assert_eq!(
        opened.proxy,
        Some(json!({"url": "http://proxy.example.test:8080/"}))
    );
}

#[tokio::test]
async fn proxy_credentials_preserve_significant_whitespace() {
    let state = encryption_state();
    let protected = state
        .protect_provider_catalog_provider(&sample_provider(
            "provider-spaces",
            Some(json!({
                "url": "http://proxy.example.test:8080",
                "username": " alice ",
                "password": " pass phrase "
            })),
        ))
        .expect("proxy credentials should seal");
    let stored = serde_json::to_string(&protected.proxy).expect("proxy should serialize");
    assert!(!stored.contains(" alice "));
    assert!(!stored.contains(" pass phrase "));

    let opened = state
        .open_provider_catalog_provider(protected)
        .await
        .expect("sealed proxy credentials should open");
    assert_eq!(opened.proxy.as_ref().unwrap()["username"], " alice ");
    assert_eq!(opened.proxy.as_ref().unwrap()["password"], " pass phrase ");
}

#[tokio::test]
async fn proxy_credential_aliases_are_migrated_to_encrypted_canonical_fields() {
    let state = encryption_state();
    let protected = state
        .protect_provider_catalog_provider(&sample_provider(
            "provider-aliases",
            Some(json!({
                "proxy_url": "socks5h://proxy.example.test:1080",
                "proxy_auth": {
                    "proxy_user": "alias-user",
                    "proxy_passphrase": "alias-password"
                },
                "region": "test"
            })),
        ))
        .expect("supported proxy credential aliases should normalize");
    let stored_proxy = protected.proxy.as_ref().expect("proxy should exist");
    assert_eq!(stored_proxy["url"], "socks5h://proxy.example.test:1080");
    assert_eq!(stored_proxy["region"], "test");
    assert!(stored_proxy.get("proxy_url").is_none());
    assert!(stored_proxy.get("proxy_auth").is_none());
    assert!(stored_proxy["username"]
        .as_str()
        .is_some_and(catalog_proxy_secret_is_v2));
    assert!(stored_proxy["password"]
        .as_str()
        .is_some_and(catalog_proxy_secret_is_v2));
    let serialized = stored_proxy.to_string();
    assert!(!serialized.contains("alias-user"));
    assert!(!serialized.contains("alias-password"));

    let opened = state
        .open_provider_catalog_provider(protected)
        .await
        .expect("canonical proxy credentials should open");
    assert_eq!(opened.proxy.as_ref().unwrap()["username"], "alias-user");
    assert_eq!(opened.proxy.as_ref().unwrap()["password"], "alias-password");
}

#[test]
fn unsupported_proxy_sensitive_fields_fail_closed() {
    let state = encryption_state();
    for (id, proxy) in [
        (
            "provider-token",
            json!({
                "url": "http://proxy.example.test:8080",
                "token": "must-not-persist"
            }),
        ),
        (
            "provider-nested-secret",
            json!({
                "url": "http://proxy.example.test:8080",
                "options": {"clientSecret": "must-not-enter-extra"}
            }),
        ),
        (
            "provider-header-map",
            json!({
                "url": "http://proxy.example.test:8080",
                "headers": {"x-custom-auth": "must-not-enter-extra"}
            }),
        ),
        (
            "provider-nested-url",
            json!({
                "url": "http://proxy.example.test:8080",
                "options": {
                    "health_url": "https://alice:secret@health.example.test/?token=secret"
                }
            }),
        ),
    ] {
        let error = state
            .protect_provider_catalog_provider(&sample_provider(id, Some(proxy)))
            .expect_err("unsupported sensitive proxy fields must be rejected");
        assert!(matches!(error, GatewayError::Client { .. }));
    }
}

#[test]
fn incoming_proxy_url_is_origin_only_and_scheme_allowlisted() {
    let state = encryption_state();
    for (id, url) in [
        ("provider-ftp", "ftp://proxy.example.test:21"),
        ("provider-path", "http://proxy.example.test:8080/path"),
        (
            "provider-query",
            "http://proxy.example.test:8080/?token=secret",
        ),
        (
            "provider-fragment",
            "socks5://proxy.example.test:1080/#secret",
        ),
    ] {
        let error = state
            .protect_provider_catalog_provider(&sample_provider(id, Some(json!({"url": url}))))
            .expect_err("non-origin proxy URL must be rejected");
        assert!(matches!(error, GatewayError::Client { .. }));
    }
}

#[tokio::test]
async fn stored_proxy_url_components_are_removed_with_cas_migration() {
    let provider = sample_provider(
        "provider-url-cleanup",
        Some(json!({
            "url": "http://legacy-user:legacy-pass@proxy.example.test:8080/path?token=secret#fragment"
        })),
    );
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider],
        Vec::new(),
        Vec::new(),
    ));
    let state = state_with_repository(Arc::clone(&repository));

    let opened = state
        .list_provider_catalog_providers(false)
        .await
        .expect("legacy proxy URL should migrate")
        .pop()
        .expect("provider should exist");
    assert_eq!(
        opened.proxy.as_ref().unwrap()["url"],
        "http://proxy.example.test:8080/"
    );
    assert_eq!(opened.proxy.as_ref().unwrap()["username"], "legacy-user");
    assert_eq!(opened.proxy.as_ref().unwrap()["password"], "legacy-pass");

    let stored = repository
        .list_providers_by_ids(&["provider-url-cleanup".to_string()])
        .await
        .expect("migrated provider should load")
        .pop()
        .expect("migrated provider should exist");
    let serialized = stored.proxy.expect("stored proxy should exist").to_string();
    for secret in ["legacy-user", "legacy-pass", "token=secret", "fragment"] {
        assert!(!serialized.contains(secret));
    }
}

#[tokio::test]
async fn password_only_proxy_credentials_remain_compatible() {
    let state = encryption_state();
    let protected = state
        .protect_provider_catalog_provider(&sample_provider(
            "provider-password-only",
            Some(json!({
                "url": "http://proxy.example.test:8080",
                "password": "legacy-password"
            })),
        ))
        .expect("password-only proxy should seal");
    assert!(protected.proxy.as_ref().unwrap().get("username").is_none());
    assert!(!protected
        .proxy
        .as_ref()
        .unwrap()
        .to_string()
        .contains("legacy-password"));

    let opened = state
        .open_provider_catalog_provider(protected)
        .await
        .expect("password-only proxy should open");
    assert!(opened.proxy.as_ref().unwrap().get("username").is_none());
    assert_eq!(
        opened.proxy.as_ref().unwrap()["password"],
        "legacy-password"
    );

    let protected_from_url = state
        .protect_provider_catalog_provider(&sample_provider(
            "provider-password-only-url",
            Some(Value::String(
                "http://:url-password@proxy.example.test:8080".to_string(),
            )),
        ))
        .expect("password-only URL userinfo should normalize");
    let stored_proxy = protected_from_url.proxy.as_ref().unwrap();
    assert_eq!(stored_proxy["url"], "http://proxy.example.test:8080/");
    assert!(stored_proxy.get("username").is_none());
    assert!(stored_proxy["password"]
        .as_str()
        .is_some_and(catalog_proxy_secret_is_v2));
    assert!(!stored_proxy.to_string().contains("url-password"));
}

#[tokio::test]
async fn damaged_or_wrong_purpose_stored_proxy_ciphertext_fails_closed() {
    let encryptor = encryption_state();
    let wrong_purpose = seal_runtime_secret_payload(
        &encryptor,
        ENDPOINT_PROXY_PASSWORD_PURPOSE,
        "must-not-open-as-provider-password",
    )
    .expect("test ciphertext should seal");
    let providers = vec![
        sample_provider(
            "provider-wrong-purpose",
            Some(json!({
                "url": "http://proxy.example.test:8080",
                "username": "alice",
                "password": wrong_purpose
            })),
        ),
        sample_provider(
            "provider-damaged",
            Some(json!({
                "url": "http://proxy.example.test:8080",
                "username": "alice",
                "password": "aether-runtime-secret-v1:not-a-fernet-token"
            })),
        ),
        sample_provider(
            "provider-foreign-envelope",
            Some(json!({
                "url": "http://proxy.example.test:8080",
                "username": "alice",
                "password": "aether-payment-gateway-secret-v2:foreign"
            })),
        ),
    ];
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        providers,
        Vec::new(),
        Vec::new(),
    ));
    let state = state_with_repository(repository);

    for provider_id in [
        "provider-wrong-purpose",
        "provider-damaged",
        "provider-foreign-envelope",
    ] {
        let error = state
            .read_provider_catalog_providers_by_ids(&[provider_id.to_string()])
            .await
            .expect_err("invalid stored ciphertext must fail closed");
        assert!(matches!(&error, GatewayError::Internal(_)));
        assert!(!error.into_message().contains("must-not-open"));
    }
}

#[tokio::test]
async fn incoming_proxy_ciphertext_and_ambiguous_userinfo_are_rejected() {
    let repository = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        Vec::new(),
        Vec::new(),
        Vec::new(),
    ));
    let state = state_with_repository(Arc::clone(&repository));
    let forged = sample_provider(
        "provider-forged",
        Some(json!({
            "url": "http://proxy.example.test:8080",
            "username": "alice",
            "password": "aether-runtime-secret-v1:not-client-controlled"
        })),
    );
    let ambiguous = sample_provider(
        "provider-ambiguous",
        Some(json!({
            "url": "http://url-user:url-pass@proxy.example.test:8080",
            "username": "different-user",
            "password": "url-pass"
        })),
    );
    let foreign_envelope = sample_provider(
        "provider-foreign-envelope",
        Some(json!({
            "url": "http://proxy.example.test:8080",
            "username": "alice",
            "password": "aether-payment-gateway-secret-v2:foreign"
        })),
    );

    for provider in [&forged, &foreign_envelope, &ambiguous] {
        let error = state
            .create_provider_catalog_provider(provider, None)
            .await
            .expect_err("untrusted proxy credential representation must be rejected");
        assert!(matches!(&error, GatewayError::Client { .. }));
    }
    assert!(repository
        .list_providers(false)
        .await
        .expect("repository should remain readable")
        .is_empty());
}

#[test]
fn provider_username_envelope_is_bound_separately_from_password() {
    let state = encryption_state();
    let sealed = seal_catalog_proxy_secret_v2(
        &state,
        CatalogProxyScope::Provider,
        "provider-field-binding",
        "username",
        "separate-user",
    )
    .expect("username should seal");
    assert!(open_catalog_proxy_secret_v2(
        &state,
        CatalogProxyScope::Provider,
        "provider-field-binding",
        "password",
        &sealed,
    )
    .is_none());
}
