use aether_crypto::looks_like_python_fernet_ciphertext;
use sha2::{Digest, Sha256};

use crate::{AppState, GatewayError};

use super::{
    decrypt_catalog_secret_with_fallbacks, open_runtime_secret_payload, seal_runtime_secret_payload,
};

const AUTH_API_KEY_SECRET_MIGRATION_RETRIES: usize = 8;
const AUTH_API_KEY_SECRET_ENVELOPE_FAMILY: &str = "aether-auth-api-key-secret-";
const AUTH_API_KEY_SECRET_ENVELOPE_V2: &str = "aether-auth-api-key-secret-v2:";
const AUTH_API_KEY_SECRET_PURPOSE_V2: &str = "auth-api-key-secret-bound-v2";
const AETHER_ENVELOPE_FAMILY: &str = "aether-";

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct AuthApiKeySecretProjection {
    pub(crate) plaintext: String,
    pub(crate) protected: String,
    pub(crate) migration_required: bool,
}

fn auth_api_key_secret_purpose(
    user_id: &str,
    api_key_id: &str,
    key_hash: &str,
    is_standalone: bool,
) -> Result<String, &'static str> {
    if user_id.is_empty() {
        return Err("API-key secret owner is empty");
    }
    if api_key_id.is_empty() {
        return Err("API-key secret record ID is empty");
    }
    if key_hash.is_empty() {
        return Err("API-key secret hash is empty");
    }
    let scope = if is_standalone { "standalone" } else { "user" };
    Ok(format!(
        "{AUTH_API_KEY_SECRET_PURPOSE_V2}\0scope={scope}\0owner-bytes={}\0{user_id}\0api-key-id-bytes={}\0{api_key_id}\0hash-bytes={}\0{key_hash}\0field=key",
        user_id.len(),
        api_key_id.len(),
        key_hash.len(),
    ))
}

pub(crate) fn seal_auth_api_key_secret(
    state: &AppState,
    user_id: &str,
    api_key_id: &str,
    key_hash: &str,
    is_standalone: bool,
    plaintext: &str,
) -> Result<String, &'static str> {
    if plaintext.contains('\0') {
        return Err("API-key plaintext contains reserved secret framing");
    }
    if sha256_hex(plaintext) != key_hash {
        return Err("API-key plaintext does not match its hash");
    }
    let purpose = auth_api_key_secret_purpose(user_id, api_key_id, key_hash, is_standalone)?;
    let sealed = seal_runtime_secret_payload(state, &purpose, plaintext)
        .ok_or("API-key encryption key is not configured")?;
    Ok(format!("{AUTH_API_KEY_SECRET_ENVELOPE_V2}{sealed}"))
}

pub(crate) fn open_auth_api_key_secret(
    state: &AppState,
    record: &aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord,
) -> Result<AuthApiKeySecretProjection, &'static str> {
    let observed_raw = record
        .key_encrypted
        .as_deref()
        .ok_or("API-key ciphertext is not stored")?;
    let stored = observed_raw.trim();
    if stored.is_empty() {
        return Err("API-key ciphertext is empty");
    }
    let purpose = auth_api_key_secret_purpose(
        &record.user_id,
        &record.api_key_id,
        &record.key_hash,
        record.is_standalone,
    )?;

    let (plaintext, protected, migration_required) =
        if let Some(sealed) = stored.strip_prefix(AUTH_API_KEY_SECRET_ENVELOPE_V2) {
            let plaintext = open_runtime_secret_payload(state, &purpose, sealed)
                .ok_or("API-key secret authentication failed")?;
            (
                plaintext,
                stored.to_string(),
                observed_raw.as_bytes() != stored.as_bytes(),
            )
        } else {
            if stored.starts_with(AUTH_API_KEY_SECRET_ENVELOPE_FAMILY) {
                return Err("unsupported API-key secret envelope");
            }
            // Every purpose-bound secret family in Aether uses an `aether-` envelope. Never feed
            // a foreign or future envelope into the legacy Fernet path.
            if stored.starts_with(AETHER_ENVELOPE_FAMILY) {
                return Err("secret envelope has the wrong purpose");
            }
            if !looks_like_python_fernet_ciphertext(stored) {
                return Err("API-key secret is not an authenticated ciphertext");
            }
            let plaintext = decrypt_catalog_secret_with_fallbacks(state.encryption_key(), stored)
                .ok_or("legacy API-key secret authentication failed")?;
            let protected = seal_auth_api_key_secret(
                state,
                &record.user_id,
                &record.api_key_id,
                &record.key_hash,
                record.is_standalone,
                &plaintext,
            )?;
            (plaintext, protected, true)
        };

    if plaintext.contains('\0') {
        return Err("API-key plaintext contains reserved secret framing");
    }
    if sha256_hex(&plaintext) != record.key_hash {
        return Err("API-key plaintext integrity check failed");
    }
    Ok(AuthApiKeySecretProjection {
        plaintext,
        protected,
        migration_required,
    })
}

pub(crate) async fn decrypt_or_migrate_auth_api_key_secret(
    state: &AppState,
    initial: &aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord,
) -> Result<String, GatewayError> {
    let identity = (
        initial.user_id.clone(),
        initial.api_key_id.clone(),
        initial.key_hash.clone(),
        initial.is_standalone,
    );
    let mut current = initial.clone();

    for _ in 0..AUTH_API_KEY_SECRET_MIGRATION_RETRIES {
        if current.user_id != identity.0
            || current.api_key_id != identity.1
            || current.key_hash != identity.2
            || current.is_standalone != identity.3
        {
            return Err(api_key_secret_error(
                "stored API-key secret identity changed during migration",
            ));
        }
        let projection = open_auth_api_key_secret(state, &current)
            .map_err(|message| api_key_secret_error(message))?;
        if !projection.migration_required {
            return Ok(projection.plaintext);
        }
        let observed = current.key_encrypted.clone().ok_or_else(|| {
            api_key_secret_error("stored API-key ciphertext disappeared during migration")
        })?;
        let mutation = aether_data_runtime::repository::auth::CompareAndSwapAuthApiKeyCiphertext {
            user_id: identity.0.clone(),
            api_key_id: identity.1.clone(),
            key_hash: identity.2.clone(),
            is_standalone: identity.3,
            expected_key_encrypted: observed,
            key_encrypted: projection.protected,
        };
        if state.compare_and_swap_api_key_ciphertext(&mutation).await? {
            return Ok(projection.plaintext);
        }

        let mut matches = state
            .list_auth_api_key_export_records_by_ids(std::slice::from_ref(&identity.1))
            .await?
            .into_iter()
            .filter(|record| record.api_key_id == identity.1);
        let Some(next) = matches.next() else {
            return Err(api_key_secret_error(
                "stored API-key secret is unavailable during migration",
            ));
        };
        if matches.next().is_some() {
            return Err(api_key_secret_error(
                "stored API-key identity is not unique during migration",
            ));
        }
        current = next;
    }

    Err(api_key_secret_error(
        "stored API-key secret migration did not stabilize",
    ))
}

fn sha256_hex(value: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(value.as_bytes());
    format!("{:x}", hasher.finalize())
}

fn api_key_secret_error(message: &str) -> GatewayError {
    GatewayError::Internal(message.to_string())
}

#[cfg(test)]
mod tests;
