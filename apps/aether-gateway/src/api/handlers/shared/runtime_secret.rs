use crate::AppState;

use super::catalog::{
    decrypt_catalog_secret_with_fallbacks, encrypt_catalog_secret_with_configured_key_fallbacks,
    encrypt_catalog_secret_with_fallbacks,
};

const RUNTIME_SECRET_ENVELOPE_PREFIX: &str = "aether-runtime-secret-v1:";

pub(crate) fn seal_runtime_secret_payload(
    state: &AppState,
    purpose: &str,
    plaintext: &str,
) -> Option<String> {
    if purpose.is_empty() || plaintext.contains('\0') {
        return None;
    }
    let protected = format!("{purpose}\0{plaintext}");
    encrypt_catalog_secret_with_fallbacks(state, &protected)
        .map(|ciphertext| format!("{RUNTIME_SECRET_ENVELOPE_PREFIX}{ciphertext}"))
}

pub(crate) fn seal_runtime_secret_payload_with_encryption_key(
    encryption_key: Option<&str>,
    purpose: &str,
    plaintext: &str,
) -> Option<String> {
    if purpose.is_empty() || plaintext.contains('\0') {
        return None;
    }
    let protected = format!("{purpose}\0{plaintext}");
    encrypt_catalog_secret_with_configured_key_fallbacks(encryption_key, &protected)
        .map(|ciphertext| format!("{RUNTIME_SECRET_ENVELOPE_PREFIX}{ciphertext}"))
}

pub(crate) fn open_runtime_secret_payload(
    state: &AppState,
    purpose: &str,
    stored: &str,
) -> Option<String> {
    open_runtime_secret_payload_with_encryption_key(state.encryption_key(), purpose, stored)
}

pub(crate) fn open_runtime_secret_payload_with_encryption_key(
    encryption_key: Option<&str>,
    purpose: &str,
    stored: &str,
) -> Option<String> {
    if purpose.is_empty() {
        return None;
    }
    let ciphertext = stored.strip_prefix(RUNTIME_SECRET_ENVELOPE_PREFIX)?;
    let protected = decrypt_catalog_secret_with_fallbacks(encryption_key, ciphertext)?;
    let plaintext = protected.strip_prefix(purpose)?.strip_prefix('\0')?;
    (!plaintext.contains('\0')).then(|| plaintext.to_owned())
}

pub(crate) fn runtime_secret_payload_is_sealed(value: &str) -> bool {
    value.starts_with(RUNTIME_SECRET_ENVELOPE_PREFIX)
}

#[cfg(test)]
mod tests;
