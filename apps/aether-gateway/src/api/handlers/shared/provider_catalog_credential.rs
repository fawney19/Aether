use aether_crypto::looks_like_python_fernet_ciphertext;

use crate::AppState;

use super::{
    decrypt_catalog_secret_with_fallbacks, open_runtime_secret_payload, seal_runtime_secret_payload,
};

const PROVIDER_CATALOG_CREDENTIAL_ENVELOPE_FAMILY: &str = "aether-provider-catalog-credential-";
const PROVIDER_CATALOG_CREDENTIAL_ENVELOPE_V2: &str = "aether-provider-catalog-credential-v2:";
const PROVIDER_CATALOG_CREDENTIAL_PURPOSE_V2: &str = "provider-catalog-credential-bound-v2";
const RUNTIME_SECRET_ENVELOPE_FAMILY: &str = "aether-runtime-secret-";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProviderCatalogCredentialField {
    ApiKey,
    AuthConfig,
}

impl ProviderCatalogCredentialField {
    fn label(self) -> &'static str {
        match self {
            Self::ApiKey => "api-key",
            Self::AuthConfig => "auth-config",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ProviderCatalogCredentialProjection {
    pub(crate) plaintext: String,
    pub(crate) protected: String,
    pub(crate) migration_required: bool,
}

fn provider_catalog_credential_purpose(
    provider_id: &str,
    key_id: &str,
    field: ProviderCatalogCredentialField,
) -> Result<String, &'static str> {
    if provider_id.is_empty() {
        return Err("provider catalog credential provider_id is empty");
    }
    if key_id.is_empty() {
        return Err("provider catalog credential key_id is empty");
    }
    Ok(format!(
        "{PROVIDER_CATALOG_CREDENTIAL_PURPOSE_V2}\0provider-id-bytes={}\0{provider_id}\0key-id-bytes={}\0{key_id}\0field={}",
        provider_id.len(),
        key_id.len(),
        field.label(),
    ))
}

pub(crate) fn seal_provider_catalog_credential(
    state: &AppState,
    provider_id: &str,
    key_id: &str,
    field: ProviderCatalogCredentialField,
    plaintext: &str,
) -> Result<String, &'static str> {
    if plaintext.contains('\0') {
        return Err("provider catalog credential contains reserved framing");
    }
    let purpose = provider_catalog_credential_purpose(provider_id, key_id, field)?;
    let sealed = seal_runtime_secret_payload(state, &purpose, plaintext)
        .ok_or("provider catalog credential encryption key is not configured")?;
    Ok(format!("{PROVIDER_CATALOG_CREDENTIAL_ENVELOPE_V2}{sealed}"))
}

pub(crate) fn open_provider_catalog_credential(
    state: &AppState,
    provider_id: &str,
    key_id: &str,
    field: ProviderCatalogCredentialField,
    stored: &str,
) -> Result<ProviderCatalogCredentialProjection, &'static str> {
    let purpose = provider_catalog_credential_purpose(provider_id, key_id, field)?;
    if let Some(sealed) = stored.strip_prefix(PROVIDER_CATALOG_CREDENTIAL_ENVELOPE_V2) {
        let plaintext = open_runtime_secret_payload(state, &purpose, sealed)
            .ok_or("provider catalog credential authentication failed")?;
        if plaintext.contains('\0') {
            return Err("provider catalog credential contains reserved framing");
        }
        return Ok(ProviderCatalogCredentialProjection {
            plaintext,
            protected: stored.to_string(),
            migration_required: false,
        });
    }
    if stored.starts_with(PROVIDER_CATALOG_CREDENTIAL_ENVELOPE_FAMILY) {
        return Err("unsupported provider catalog credential envelope");
    }
    if stored.starts_with(RUNTIME_SECRET_ENVELOPE_FAMILY) || stored.starts_with("aether-") {
        return Err("Aether secret envelope has the wrong record binding");
    }
    if !looks_like_python_fernet_ciphertext(stored) {
        return Err("provider catalog credential is not an authenticated ciphertext");
    }

    let plaintext = decrypt_catalog_secret_with_fallbacks(state.encryption_key(), stored)
        .ok_or("legacy provider catalog credential authentication failed")?;
    // A stripped runtime envelope decrypts to `purpose\0payload`. Rejecting
    // reserved framing prevents it from being accepted as a legacy value.
    if plaintext.contains('\0') {
        return Err("legacy provider catalog credential contains reserved framing");
    }
    let protected =
        seal_provider_catalog_credential(state, provider_id, key_id, field, &plaintext)?;
    Ok(ProviderCatalogCredentialProjection {
        plaintext,
        protected,
        migration_required: true,
    })
}

#[cfg(test)]
mod tests;
