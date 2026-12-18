//! Provider key normalization, identity matching, and credential import.
use super::super::AdminAppState;
use super::provider_config::{is_imported_redacted_secret, normalize_import_endpoint_format};
use crate::api::handlers::admin::provider::oauth::provisioning::ensure_codex_credential_generation_rotated;
use crate::execution::serving::build_provider_key_pool_score_upsert;
use crate::GatewayError;
use aether_admin::system::AdminSystemConfigProviderKey as ImportedProviderKey;
use aether_data_contracts::repository::pool_scores::PoolMemberScoreUpsertMode;
use aether_scheduling_runtime::provider_pool_config;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

pub(super) fn imported_key_auth_type(item: &ImportedProviderKey) -> String {
    item.auth_type
        .as_deref()
        .unwrap_or("api_key")
        .trim()
        .to_ascii_lowercase()
}

fn imported_service_account_email(config: Option<&Value>) -> Option<String> {
    match config {
        Some(Value::Object(map)) => map
            .get("client_email")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned),
        Some(Value::String(raw)) => serde_json::from_str::<Value>(raw)
            .ok()
            .and_then(|value| imported_service_account_email(Some(&value))),
        _ => None,
    }
}

pub(super) fn imported_provider_credential_identity(
    imported_key: &ImportedProviderKey,
    auth_type: &str,
    normalized_auth_config: Option<&Value>,
) -> Option<String> {
    if matches!(auth_type, "api_key" | "bearer") {
        return imported_key
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| format!("secret:{value}"));
    }
    if matches!(auth_type, "service_account" | "vertex_ai") {
        return imported_service_account_email(normalized_auth_config)
            .map(|email| format!("service_account:{email}"));
    }
    None
}

pub(super) fn build_import_key_match_name(item: &ImportedProviderKey) -> Option<String> {
    item.name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn normalize_selected_import_key_format(
    value: &str,
    allowed_formats: &BTreeSet<String>,
) -> Option<String> {
    let normalized = normalize_import_endpoint_format(value).ok()?;
    allowed_formats.contains(&normalized).then_some(normalized)
}

fn normalize_import_key_format_scoped_list(
    value: Option<&Value>,
    normalized_api_formats: &[String],
) -> Option<Value> {
    let value = value?;
    let Value::Array(items) = value else {
        return Some(value.clone());
    };
    let allowed_formats = normalized_api_formats
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut seen = BTreeSet::new();
    let mut normalized = Vec::new();
    for item in items {
        let Some(raw) = item
            .as_str()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            continue;
        };
        let Some(api_format) = normalize_selected_import_key_format(raw, &allowed_formats) else {
            continue;
        };
        if seen.insert(api_format.clone()) {
            normalized.push(json!(api_format));
        }
    }
    Some(Value::Array(normalized))
}

fn normalize_import_key_format_scoped_object(
    value: Option<&Value>,
    normalized_api_formats: &[String],
) -> Option<Value> {
    let value = value?;
    let Value::Object(map) = value else {
        return Some(value.clone());
    };
    let allowed_formats = normalized_api_formats
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut normalized = Map::new();
    for (key, value) in map {
        let Some(api_format) = normalize_selected_import_key_format(key, &allowed_formats) else {
            continue;
        };
        normalized.insert(api_format, value.clone());
    }
    Some(Value::Object(normalized))
}

pub(super) fn normalize_import_key_raw_payload(
    raw_key: &Map<String, Value>,
    auth_type: &str,
    normalized_api_formats: &[String],
    normalized_auth_config: Option<Value>,
    credentials_not_exported: bool,
) -> Map<String, Value> {
    let mut payload = raw_key.clone();
    payload.remove("credential_state");
    if credentials_not_exported {
        payload.remove("api_key");
        payload.remove("auth_config");
    }
    if auth_type == "oauth" {
        payload.remove("api_key");
    }
    payload.insert("api_formats".to_string(), json!(normalized_api_formats));
    if let Some(auth_type_by_format) = normalize_import_key_format_scoped_object(
        raw_key.get("auth_type_by_format"),
        normalized_api_formats,
    ) {
        payload.insert("auth_type_by_format".to_string(), auth_type_by_format);
    }
    if let Some(allow_auth_channel_mismatch_formats) = normalize_import_key_format_scoped_list(
        raw_key.get("allow_auth_channel_mismatch_formats"),
        normalized_api_formats,
    ) {
        payload.insert(
            "allow_auth_channel_mismatch_formats".to_string(),
            allow_auth_channel_mismatch_formats,
        );
    }
    if !credentials_not_exported {
        if let Some(auth_config) = normalized_auth_config {
            payload.insert("auth_config".to_string(), auth_config);
        } else if raw_key.contains_key("auth_config") {
            payload.insert("auth_config".to_string(), Value::Null);
        }
    }
    payload
}

pub(super) fn apply_imported_oauth_key_credentials(
    state: &AdminAppState<'_>,
    provider_type: &str,
    previous_codex_credential_generation: Option<&str>,
    raw_key: &Map<String, Value>,
    normalized_auth_config: Option<&Value>,
    record: &mut aether_data_contracts::repository::provider_catalog::StoredProviderCatalogKey,
) -> Result<bool, String> {
    let previous_encrypted_api_key = record.encrypted_api_key.clone();
    let previous_encrypted_auth_config = record.encrypted_auth_config.clone();
    let mut credentials_supplied = false;
    let mut api_key_supplied = false;
    if let Some(api_key_value) = raw_key.get("api_key") {
        let plaintext = api_key_value
            .as_str()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        if plaintext.is_some_and(is_imported_redacted_secret) {
            return Err("Provider Key 脱敏占位符不能作为凭据导入".to_string());
        }
        record.encrypted_api_key = match plaintext {
            Some(plaintext) => {
                credentials_supplied = true;
                api_key_supplied = true;
                Some(
                    state
                        .app()
                        .seal_provider_catalog_key_api_key(
                            &record.provider_id,
                            &record.id,
                            plaintext,
                        )
                        .map_err(GatewayError::into_message)?,
                )
            }
            None => None,
        };
    }

    if raw_key.contains_key("auth_config") {
        record.encrypted_auth_config = match normalized_auth_config {
            Some(auth_config) => {
                credentials_supplied |= imported_oauth_auth_config_has_credentials(auth_config);
                let plaintext =
                    serde_json::to_string(auth_config).map_err(|err| err.to_string())?;
                Some(
                    state
                        .app()
                        .seal_provider_catalog_key_auth_config(
                            &record.provider_id,
                            &record.id,
                            &plaintext,
                        )
                        .map_err(GatewayError::into_message)?,
                )
            }
            None => None,
        };
    }
    record.expires_at_unix_secs = imported_oauth_expiry_after_import(
        record.expires_at_unix_secs,
        raw_key.contains_key("auth_config"),
        normalized_auth_config,
        api_key_supplied,
    );

    let credential_material_changed = record.encrypted_api_key != previous_encrypted_api_key
        || record.encrypted_auth_config != previous_encrypted_auth_config;
    if credentials_supplied {
        record.oauth_invalid_at_unix_secs = None;
        record.oauth_invalid_reason = None;
    }
    if credential_material_changed {
        ensure_codex_credential_generation_rotated(
            record,
            provider_type,
            previous_codex_credential_generation,
        );
    }

    Ok(credentials_supplied)
}

pub(super) fn imported_oauth_auth_config_has_credentials(value: &Value) -> bool {
    const CREDENTIAL_FIELDS: &[&str] = &[
        "access_token",
        "accessToken",
        "api_key",
        "apiKey",
        "auth_token",
        "authToken",
        "cf_clearance",
        "cfClearance",
        "cf_cookies",
        "cfCookies",
        "cookie",
        "cookieHeader",
        "cookies",
        "id_token",
        "idToken",
        "refresh_token",
        "refreshToken",
        "session_token",
        "sessionToken",
        "sso_rw_token",
        "ssoRwToken",
        "sso_token",
        "ssoToken",
        "token",
    ];

    match value {
        Value::Object(object) => object.iter().any(|(key, value)| {
            (CREDENTIAL_FIELDS.contains(&key.as_str()) && imported_credential_value_present(value))
                || imported_oauth_auth_config_has_credentials(value)
        }),
        Value::Array(items) => items.iter().any(imported_oauth_auth_config_has_credentials),
        _ => false,
    }
}

fn imported_credential_value_present(value: &Value) -> bool {
    match value {
        Value::String(value) => !value.trim().is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(object) => !object.is_empty(),
        _ => false,
    }
}

fn imported_oauth_expires_at_unix_secs(normalized_auth_config: Option<&Value>) -> Option<u64> {
    let object = normalized_auth_config?.as_object()?;
    for field in ["expires_at", "expiresAt", "expiry", "exp"] {
        let Some(value) = object.get(field) else {
            continue;
        };
        match value {
            Value::Number(number) => {
                if let Some(expires_at) = number.as_u64() {
                    return Some(expires_at);
                }
            }
            Value::String(raw) => {
                if let Ok(expires_at) = raw.trim().parse::<u64>() {
                    return Some(expires_at);
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) fn imported_oauth_expiry_after_import(
    current: Option<u64>,
    auth_config_present: bool,
    normalized_auth_config: Option<&Value>,
    api_key_supplied: bool,
) -> Option<u64> {
    if auth_config_present {
        imported_oauth_expires_at_unix_secs(normalized_auth_config)
    } else if api_key_supplied {
        None
    } else {
        current
    }
}

pub(super) async fn seed_imported_oauth_pool_score(
    state: &AdminAppState<'_>,
    provider_id: &str,
    key: &aether_data_contracts::repository::provider_catalog::StoredProviderCatalogKey,
    now_unix_secs: u64,
) -> Result<(), GatewayError> {
    let provider_id = provider_id.to_string();
    let provider = state
        .read_provider_catalog_providers_by_ids(std::slice::from_ref(&provider_id))
        .await?
        .pop();
    let Some(provider) = provider else {
        return Ok(());
    };
    let Some(pool_config) = provider_pool_config(&provider) else {
        return Ok(());
    };
    if !key.is_active || key.provider_id != provider.id {
        return Ok(());
    }

    let upsert = build_provider_key_pool_score_upsert(
        key,
        provider.provider_type.as_str(),
        None,
        now_unix_secs,
        pool_config.score_rules,
    );
    state
        .app()
        .data
        .upsert_pool_member_score_with_mode(upsert, PoolMemberScoreUpsertMode::OAuthRecovery)
        .await
        .map_err(|error| {
            GatewayError::Internal(format!(
                "failed to recover OAuth pool score for key '{}': {error}",
                key.id
            ))
        })?;
    Ok(())
}

pub(super) fn find_imported_provider_key_index(
    state: &AdminAppState<'_>,
    imported_key: &ImportedProviderKey,
    auth_type: &str,
    normalized_auth_config: Option<&Value>,
    existing_keys: &[aether_data_contracts::repository::provider_catalog::StoredProviderCatalogKey],
) -> Result<Option<usize>, String> {
    if auth_type == "api_key" {
        let target_key = imported_key
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        for (index, existing_key) in existing_keys.iter().enumerate() {
            let decrypted_existing = state
                .app()
                .decrypt_provider_catalog_key_api_key(existing_key)
                .map_err(GatewayError::into_message)?;
            if target_key
                .zip(decrypted_existing.as_deref())
                .is_some_and(|(target, decrypted)| decrypted == target)
            {
                return Ok(Some(index));
            }
        }
        Ok(None)
    } else if matches!(auth_type, "service_account" | "vertex_ai") {
        let target_email = imported_service_account_email(normalized_auth_config);
        for (index, existing_key) in existing_keys.iter().enumerate() {
            let existing_email = imported_existing_provider_auth_config(state, existing_key)?
                .and_then(|config| {
                    config
                        .get("client_email")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(ToOwned::to_owned)
                });
            if target_email
                .as_deref()
                .zip(existing_email.as_deref())
                .is_some_and(|(target, existing)| target == existing)
            {
                return Ok(Some(index));
            }
        }
        Ok(None)
    } else {
        Ok(
            build_import_key_match_name(imported_key).and_then(|target_name| {
                existing_keys.iter().position(|existing_key| {
                    existing_key
                        .auth_type
                        .trim()
                        .eq_ignore_ascii_case(auth_type)
                        && existing_key.name == target_name
                })
            }),
        )
    }
}

fn imported_existing_provider_auth_config(
    state: &AdminAppState<'_>,
    key: &aether_data_contracts::repository::provider_catalog::StoredProviderCatalogKey,
) -> Result<Option<Map<String, Value>>, String> {
    let Some(plaintext) = state
        .app()
        .decrypt_provider_catalog_key_auth_config(key)
        .map_err(GatewayError::into_message)?
    else {
        return Ok(None);
    };
    let value = serde_json::from_str::<Value>(&plaintext).map_err(|_| {
        format!(
            "Provider Key '{}' 已保存的 auth_config 不是有效 JSON",
            key.name
        )
    })?;
    value.as_object().cloned().map(Some).ok_or_else(|| {
        format!(
            "Provider Key '{}' 已保存的 auth_config 不是 JSON 对象",
            key.name
        )
    })
}

pub(super) fn prevalidate_imported_provider_key_uniqueness(
    state: &AdminAppState<'_>,
    imported_key: &ImportedProviderKey,
    auth_type: &str,
    normalized_auth_config: Option<&Value>,
    existing_keys: &[aether_data_contracts::repository::provider_catalog::StoredProviderCatalogKey],
) -> Result<(), String> {
    if matches!(auth_type, "api_key" | "bearer") {
        let Some(target_key) = imported_key
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return Ok(());
        };
        let target_key = target_key.to_string();
        for existing in existing_keys.iter().filter(|existing| {
            matches!(
                existing.auth_type.trim().to_ascii_lowercase().as_str(),
                "api_key" | "bearer"
            )
        }) {
            let Some(decrypted) = state
                .app()
                .decrypt_provider_catalog_key_api_key(existing)
                .map_err(GatewayError::into_message)?
            else {
                continue;
            };
            if decrypted != "__placeholder__" && decrypted == target_key {
                return Err(format!(
                    "该 API Key 已存在于当前 Provider 中（名称: {}）",
                    existing.name
                ));
            }
        }
    }

    if auth_type == "service_account" {
        let Some(target_email) = imported_service_account_email(normalized_auth_config) else {
            return Ok(());
        };
        let target_email = target_email.to_string();
        for existing in existing_keys.iter().filter(|existing| {
            matches!(
                existing.auth_type.trim().to_ascii_lowercase().as_str(),
                "service_account" | "vertex_ai"
            )
        }) {
            let Some(existing_email) = imported_existing_provider_auth_config(state, existing)?
                .and_then(|config| {
                    config
                        .get("client_email")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(ToOwned::to_owned)
                })
            else {
                continue;
            };
            if existing_email == target_email {
                return Err(format!(
                    "该 Service Account ({target_email}) 已存在于当前 Provider 中（名称: {}）",
                    existing.name
                ));
            }
        }
    }
    Ok(())
}
