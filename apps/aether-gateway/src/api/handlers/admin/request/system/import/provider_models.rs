//! Build provider-model mappings and normalize legacy OAuth provider definitions.
use super::provider_config::{
    normalize_optional_price, prepare_imported_secret_safe_json, trim_required,
};
use crate::api::handlers::admin::shared::{
    normalize_json_array, normalize_json_object, normalize_string_list,
};
use aether_admin::system::{
    AdminSystemConfigOAuthProvider as ImportedOAuthProvider,
    AdminSystemConfigProviderModel as ImportedProviderModel,
};
use aether_data_contracts::repository::global_models::UpsertAdminProviderModelRecord;
use aether_data_runtime::repository::oauth_providers::{
    EncryptedSecretUpdate, UpsertOAuthProviderConfigRecord,
};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use uuid::Uuid;

pub(super) fn build_import_provider_model_record(
    provider_id: &str,
    existing_id: Option<&str>,
    existing: Option<&aether_data_contracts::repository::global_models::StoredAdminProviderModel>,
    global_model_id: &str,
    item: &ImportedProviderModel,
    credentials_not_exported: bool,
) -> Result<UpsertAdminProviderModelRecord, String> {
    let provider_model_name = trim_required(&item.provider_model_name, "provider_model_name")?;
    let provider_model_mappings = normalize_json_array(
        prepare_imported_secret_safe_json(
            existing.and_then(|model| model.provider_model_mappings.as_ref()),
            item.provider_model_mappings.clone(),
            credentials_not_exported,
        ),
        "provider_model_mappings",
    )?;
    let price_per_request = normalize_optional_price(item.price_per_request, "price_per_request")?;
    let tiered_pricing = normalize_json_object(
        prepare_imported_secret_safe_json(
            existing.and_then(|model| model.tiered_pricing.as_ref()),
            item.tiered_pricing.clone(),
            credentials_not_exported,
        ),
        "tiered_pricing",
    )?;
    let config = normalize_json_object(
        prepare_imported_secret_safe_json(
            existing.and_then(|model| model.config.as_ref()),
            item.config.clone(),
            credentials_not_exported,
        ),
        "config",
    )?;

    UpsertAdminProviderModelRecord::new(
        existing_id
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| Uuid::new_v4().to_string()),
        provider_id.to_string(),
        global_model_id.to_string(),
        provider_model_name,
        provider_model_mappings,
        price_per_request,
        tiered_pricing,
        item.supports_vision,
        item.supports_function_calling,
        item.supports_streaming,
        item.supports_extended_thinking,
        item.supports_image_generation,
        item.is_active,
        true,
        config,
    )
    .map_err(|err| err.to_string())
}

pub(super) fn build_imported_oauth_provider_record(
    oauth_provider: &ImportedOAuthProvider,
    client_secret_encrypted: EncryptedSecretUpdate,
) -> Result<UpsertOAuthProviderConfigRecord, String> {
    let record = UpsertOAuthProviderConfigRecord {
        provider_type: trim_required(&oauth_provider.provider_type, "provider_type")?,
        display_name: trim_required(&oauth_provider.display_name, "display_name")?,
        client_id: trim_required(&oauth_provider.client_id, "client_id")?,
        client_secret_encrypted,
        authorization_url_override: oauth_provider
            .authorization_url_override
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned),
        token_url_override: oauth_provider
            .token_url_override
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned),
        userinfo_url_override: oauth_provider
            .userinfo_url_override
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned),
        scopes: normalize_string_list(oauth_provider.scopes.clone()),
        redirect_uri: trim_required(&oauth_provider.redirect_uri, "redirect_uri")?,
        frontend_callback_url: trim_required(
            &oauth_provider.frontend_callback_url,
            "frontend_callback_url",
        )?,
        attribute_mapping: normalize_json_object(
            oauth_provider.attribute_mapping.clone(),
            "attribute_mapping",
        )?,
        extra_config: normalize_json_object(oauth_provider.extra_config.clone(), "extra_config")?,
        icon_url: None,
        is_enabled: oauth_provider.is_enabled,
    };
    record.validate().map_err(|err| err.to_string())?;
    Ok(record)
}

fn is_custom_identity_oauth_provider_type(provider_type: &str) -> bool {
    let provider_type = provider_type.trim().to_ascii_lowercase();
    provider_type == "custom_oidc"
        || provider_type.starts_with("custom_oidc_")
        || provider_type.starts_with("custom_")
        || provider_type.starts_with("oidc_")
}

fn legacy_custom_oauth_provider_type(provider_type: &str) -> String {
    let normalized = provider_type.trim().to_ascii_lowercase();
    let mut suffix = String::with_capacity(normalized.len());
    let mut previous_was_separator = false;
    for character in normalized.chars() {
        if character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-' {
            suffix.push(character);
            previous_was_separator = false;
        } else if !previous_was_separator {
            suffix.push('_');
            previous_was_separator = true;
        }
    }
    let suffix = suffix.trim_matches(['_', '-']);
    let candidate = format!("custom_{suffix}");
    if !suffix.is_empty() && candidate.len() <= 64 {
        candidate
    } else {
        let digest = format!("{:x}", Sha256::digest(normalized.as_bytes()));
        format!("custom_legacy_{}", &digest[..16])
    }
}

fn legacy_oauth_endpoint_domains(
    oauth_provider: &ImportedOAuthProvider,
) -> Result<Vec<String>, String> {
    let mut domains = BTreeSet::new();
    for (field, value) in [
        (
            "authorization_url_override",
            oauth_provider.authorization_url_override.as_deref(),
        ),
        (
            "token_url_override",
            oauth_provider.token_url_override.as_deref(),
        ),
        (
            "userinfo_url_override",
            oauth_provider.userinfo_url_override.as_deref(),
        ),
    ] {
        let value = value
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("legacy custom OAuth provider is missing {field}"))?;
        let parsed = url::Url::parse(value)
            .map_err(|_| format!("legacy custom OAuth provider has invalid {field}"))?;
        let host = parsed
            .host_str()
            .map(|host| host.trim_end_matches('.').to_ascii_lowercase())
            .filter(|host| !host.is_empty())
            .ok_or_else(|| format!("legacy custom OAuth provider has invalid {field}"))?;
        domains.insert(host);
    }
    Ok(domains.into_iter().collect())
}

pub(super) fn normalize_legacy_imported_oauth_provider(
    mut oauth_provider: ImportedOAuthProvider,
    source_version: &str,
) -> Result<ImportedOAuthProvider, String> {
    if !matches!(source_version.trim(), "2.0" | "2.1" | "2.2") {
        return Ok(oauth_provider);
    }

    let original_provider_type =
        trim_required(&oauth_provider.provider_type, "provider_type")?.to_ascii_lowercase();
    if original_provider_type == "linuxdo" {
        oauth_provider.provider_type = original_provider_type;
        return Ok(oauth_provider);
    }

    let mut requires_review = false;
    if is_custom_identity_oauth_provider_type(&original_provider_type) {
        oauth_provider.provider_type = original_provider_type;
    } else {
        oauth_provider.provider_type = legacy_custom_oauth_provider_type(&original_provider_type);
        requires_review = true;
    }

    let mut extra_config = match oauth_provider.extra_config.take() {
        Some(Value::Object(config)) => config,
        Some(_) => return Err("extra_config must be an object".to_string()),
        None => Map::new(),
    };
    let has_allowed_domains = extra_config
        .get("allowed_domains")
        .or_else(|| extra_config.get("oauth_allowed_domains"))
        .and_then(Value::as_array)
        .is_some_and(|domains| !domains.is_empty());
    if !has_allowed_domains {
        extra_config.insert(
            "allowed_domains".to_string(),
            serde_json::to_value(legacy_oauth_endpoint_domains(&oauth_provider)?)
                .map_err(|err| err.to_string())?,
        );
        requires_review = true;
    }
    oauth_provider.extra_config = Some(Value::Object(extra_config));
    if requires_review {
        oauth_provider.is_enabled = false;
    }
    Ok(oauth_provider)
}
