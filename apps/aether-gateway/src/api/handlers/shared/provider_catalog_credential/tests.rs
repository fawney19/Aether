use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;

use super::{
    open_provider_catalog_credential, seal_provider_catalog_credential,
    ProviderCatalogCredentialField, PROVIDER_CATALOG_CREDENTIAL_ENVELOPE_V2,
};
use crate::api::handlers::shared::{
    encrypt_catalog_secret_with_fallbacks, seal_runtime_secret_payload,
};
use crate::{data::GatewayDataState, AppState};

fn state_with_encryption_key() -> AppState {
    AppState::new()
        .expect("test state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled().with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        )
}

#[test]
fn v2_round_trip_binds_provider_key_and_field() {
    let state = state_with_encryption_key();
    for field in [
        ProviderCatalogCredentialField::ApiKey,
        ProviderCatalogCredentialField::AuthConfig,
    ] {
        let sealed =
            seal_provider_catalog_credential(&state, "provider-1", "key-1", field, "secret-value")
                .expect("credential should seal");
        assert!(sealed.starts_with(PROVIDER_CATALOG_CREDENTIAL_ENVELOPE_V2));
        assert_eq!(
            open_provider_catalog_credential(&state, "provider-1", "key-1", field, &sealed,)
                .expect("credential should open")
                .plaintext,
            "secret-value"
        );
        assert!(
            open_provider_catalog_credential(&state, "provider-2", "key-1", field, &sealed,)
                .is_err()
        );
        assert!(
            open_provider_catalog_credential(&state, "provider-1", "key-2", field, &sealed,)
                .is_err()
        );
        let other_field = match field {
            ProviderCatalogCredentialField::ApiKey => ProviderCatalogCredentialField::AuthConfig,
            ProviderCatalogCredentialField::AuthConfig => ProviderCatalogCredentialField::ApiKey,
        };
        assert!(open_provider_catalog_credential(
            &state,
            "provider-1",
            "key-1",
            other_field,
            &sealed,
        )
        .is_err());
    }
}

#[test]
fn v2_reader_rejects_tampering_unknown_envelopes_and_stripping() {
    let state = state_with_encryption_key();
    let sealed = seal_provider_catalog_credential(
        &state,
        "provider-1",
        "key-1",
        ProviderCatalogCredentialField::ApiKey,
        "secret-value",
    )
    .expect("credential should seal");

    let mut tampered = sealed.clone().into_bytes();
    let last = tampered
        .last_mut()
        .expect("sealed value should not be empty");
    *last = if *last == b'A' { b'B' } else { b'A' };
    let tampered = String::from_utf8(tampered).expect("ciphertext should remain UTF-8");
    assert!(open_provider_catalog_credential(
        &state,
        "provider-1",
        "key-1",
        ProviderCatalogCredentialField::ApiKey,
        &tampered,
    )
    .is_err());

    for invalid in [
        "aether-provider-catalog-credential-v3:unknown",
        "aether-payment-gateway-secret-v2:foreign",
        "plaintext-secret",
    ] {
        assert!(open_provider_catalog_credential(
            &state,
            "provider-1",
            "key-1",
            ProviderCatalogCredentialField::ApiKey,
            invalid,
        )
        .is_err());
    }
    let other_runtime = seal_runtime_secret_payload(&state, "another-purpose", "secret")
        .expect("runtime secret should seal");
    assert!(open_provider_catalog_credential(
        &state,
        "provider-1",
        "key-1",
        ProviderCatalogCredentialField::ApiKey,
        &other_runtime,
    )
    .is_err());

    let stripped = sealed
        .strip_prefix(PROVIDER_CATALOG_CREDENTIAL_ENVELOPE_V2)
        .and_then(|value| value.strip_prefix("aether-runtime-secret-v1:"))
        .expect("test value should contain both envelope layers");
    assert!(open_provider_catalog_credential(
        &state,
        "provider-1",
        "key-1",
        ProviderCatalogCredentialField::ApiKey,
        stripped,
    )
    .is_err());
}

#[test]
fn only_real_legacy_fernet_values_are_migrated() {
    let state = state_with_encryption_key();
    let legacy = encrypt_catalog_secret_with_fallbacks(&state, "legacy-secret")
        .expect("legacy credential should encrypt");
    let opened = open_provider_catalog_credential(
        &state,
        "provider-1",
        "key-1",
        ProviderCatalogCredentialField::AuthConfig,
        &legacy,
    )
    .expect("legacy credential should migrate");
    assert_eq!(opened.plaintext, "legacy-secret");
    assert!(opened.migration_required);
    assert!(opened
        .protected
        .starts_with(PROVIDER_CATALOG_CREDENTIAL_ENVELOPE_V2));
}
