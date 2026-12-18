use crate::api::handlers::admin::request::AdminAppState;
use crate::api::handlers::shared::{masked_secret_display, open_auth_api_key_secret};
use crate::providers::provider_key_auth::{
    provider_key_auth_config_is_agent_identity, provider_key_auth_config_uses_header_authorization,
};
use aether_data_contracts::repository::provider_catalog::StoredProviderCatalogKey;

pub(super) fn admin_monitoring_masked_user_api_key_prefix(
    state: &AdminAppState<'_>,
    record: &aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord,
) -> Option<String> {
    let projection = open_auth_api_key_secret(state.app(), record).ok()?;
    Some(masked_secret_display(&projection.plaintext, 10, 4, "..."))
}

pub(super) fn admin_monitoring_masked_provider_key_prefix(
    state: &AdminAppState<'_>,
    key: &StoredProviderCatalogKey,
    provider_type: &str,
) -> Option<String> {
    match key.auth_type.trim() {
        "service_account" | "vertex_ai" => Some("[Service Account]".to_string()),
        "oauth" => {
            let auth_config = state.parse_catalog_auth_config_json(key);
            if provider_key_auth_config_is_agent_identity(provider_type, auth_config.as_ref()) {
                Some("[Agent Identity]".to_string())
            } else if provider_key_auth_config_uses_header_authorization(auth_config.as_ref()) {
                Some("[OAuth Header]".to_string())
            } else {
                Some("[OAuth Token]".to_string())
            }
        }
        _ => {
            let full_key = state
                .app()
                .decrypt_provider_catalog_key_api_key(key)
                .ok()
                .flatten()?;
            Some(masked_secret_display(&full_key, 8, 4, "***"))
        }
    }
}

pub(super) fn admin_monitoring_cache_affinity_sort_value(value: Option<&serde_json::Value>) -> f64 {
    let Some(value) = value else {
        return 0.0;
    };
    if let Some(number) = value.as_f64() {
        return number;
    }
    if let Some(number) = value.as_i64() {
        return number as f64;
    }
    if let Some(number) = value.as_u64() {
        return number as f64;
    }
    if let Some(text) = value.as_str() {
        if let Ok(number) = text.parse::<f64>() {
            return number;
        }
        if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(text) {
            return parsed.timestamp() as f64;
        }
    }
    0.0
}

#[cfg(test)]
mod tests;
