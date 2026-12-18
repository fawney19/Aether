use aether_contracts::redact_url_for_debug;
use aether_data_types::DataLayerError;
use aether_provider_catalog::repository::{
    StoredProviderCatalogEndpoint, StoredProviderCatalogKey, StoredProviderCatalogProvider,
};
use async_trait::async_trait;

use super::auth_config::{absorb_local_auth_config_safe_subset, LocalAuthConfigAbsorption};

mod mapping;

use self::mapping::{fallback_encryption_keys, map_endpoint, map_key, map_provider};

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct GatewayProviderTransportSnapshot {
    pub provider: GatewayProviderTransportProvider,
    pub endpoint: GatewayProviderTransportEndpoint,
    pub key: GatewayProviderTransportKey,
}

#[derive(Clone, PartialEq, serde::Serialize)]
pub struct GatewayProviderTransportProvider {
    pub id: String,
    pub name: String,
    pub provider_type: String,
    pub website: Option<String>,
    pub is_active: bool,
    pub keep_priority_on_conversion: bool,
    pub enable_format_conversion: bool,
    pub concurrent_limit: Option<i32>,
    pub max_retries: Option<i32>,
    #[serde(skip_serializing)]
    pub proxy: Option<serde_json::Value>,
    pub request_timeout_secs: Option<f64>,
    pub stream_first_byte_timeout_secs: Option<f64>,
    #[serde(skip_serializing)]
    pub config: Option<serde_json::Value>,
}

impl std::fmt::Debug for GatewayProviderTransportProvider {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GatewayProviderTransportProvider")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("provider_type", &self.provider_type)
            .field(
                "website",
                &self.website.as_deref().map(redact_url_for_debug),
            )
            .field("is_active", &self.is_active)
            .field(
                "keep_priority_on_conversion",
                &self.keep_priority_on_conversion,
            )
            .field("enable_format_conversion", &self.enable_format_conversion)
            .field("concurrent_limit", &self.concurrent_limit)
            .field("max_retries", &self.max_retries)
            .field("has_proxy", &self.proxy.is_some())
            .field("request_timeout_secs", &self.request_timeout_secs)
            .field(
                "stream_first_byte_timeout_secs",
                &self.stream_first_byte_timeout_secs,
            )
            .field("has_config", &self.config.is_some())
            .finish()
    }
}

#[derive(Clone, PartialEq, serde::Serialize)]
pub struct GatewayProviderTransportEndpoint {
    pub id: String,
    pub provider_id: String,
    pub api_format: String,
    pub api_family: Option<String>,
    pub endpoint_kind: Option<String>,
    pub is_active: bool,
    pub base_url: String,
    #[serde(skip_serializing)]
    pub header_rules: Option<serde_json::Value>,
    #[serde(skip_serializing)]
    pub body_rules: Option<serde_json::Value>,
    pub max_retries: Option<i32>,
    pub custom_path: Option<String>,
    #[serde(skip_serializing)]
    pub config: Option<serde_json::Value>,
    #[serde(skip_serializing)]
    pub format_acceptance_config: Option<serde_json::Value>,
    #[serde(skip_serializing)]
    pub proxy: Option<serde_json::Value>,
}

impl std::fmt::Debug for GatewayProviderTransportEndpoint {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GatewayProviderTransportEndpoint")
            .field("id", &self.id)
            .field("provider_id", &self.provider_id)
            .field("api_format", &self.api_format)
            .field("api_family", &self.api_family)
            .field("endpoint_kind", &self.endpoint_kind)
            .field("is_active", &self.is_active)
            .field("base_url", &redact_url_for_debug(&self.base_url))
            .field("has_header_rules", &self.header_rules.is_some())
            .field("has_body_rules", &self.body_rules.is_some())
            .field("max_retries", &self.max_retries)
            .field(
                "custom_path_len",
                &self.custom_path.as_ref().map(String::len),
            )
            .field("has_config", &self.config.is_some())
            .field(
                "has_format_acceptance_config",
                &self.format_acceptance_config.is_some(),
            )
            .field("has_proxy", &self.proxy.is_some())
            .finish()
    }
}

#[derive(Clone, PartialEq, serde::Serialize)]
pub struct GatewayProviderTransportKey {
    pub id: String,
    pub provider_id: String,
    pub name: String,
    pub auth_type: String,
    pub is_active: bool,
    pub api_formats: Option<Vec<String>>,
    pub auth_type_by_format: Option<serde_json::Value>,
    pub allow_auth_channel_mismatch_formats: Option<serde_json::Value>,
    pub allowed_models: Option<Vec<String>>,
    pub capabilities: Option<serde_json::Value>,
    pub rate_multipliers: Option<serde_json::Value>,
    pub global_priority_by_format: Option<serde_json::Value>,
    pub expires_at_unix_secs: Option<u64>,
    #[serde(skip_serializing)]
    pub proxy: Option<serde_json::Value>,
    #[serde(skip_serializing)]
    pub fingerprint: Option<serde_json::Value>,
    #[serde(skip_serializing)]
    pub upstream_metadata: Option<serde_json::Value>,
    #[serde(skip_serializing)]
    pub decrypted_api_key: String,
    #[serde(skip_serializing)]
    pub decrypted_auth_config: Option<String>,
}

impl std::fmt::Debug for GatewayProviderTransportKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GatewayProviderTransportKey")
            .field("id", &self.id)
            .field("provider_id", &self.provider_id)
            .field("name", &self.name)
            .field("auth_type", &self.auth_type)
            .field("is_active", &self.is_active)
            .field("api_formats", &self.api_formats)
            .field("allowed_models", &self.allowed_models)
            .field("expires_at_unix_secs", &self.expires_at_unix_secs)
            .field("has_proxy", &self.proxy.is_some())
            .field("has_fingerprint", &self.fingerprint.is_some())
            .field("has_upstream_metadata", &self.upstream_metadata.is_some())
            .field("decrypted_api_key", &"[REDACTED]")
            .field(
                "decrypted_auth_config",
                &self.decrypted_auth_config.as_ref().map(|_| "[REDACTED]"),
            )
            .finish_non_exhaustive()
    }
}

#[async_trait]
pub trait ProviderTransportSnapshotSource: Send + Sync {
    fn encryption_key(&self) -> Option<&str>;

    async fn list_provider_catalog_providers_by_ids(
        &self,
        ids: &[String],
    ) -> Result<Vec<StoredProviderCatalogProvider>, DataLayerError>;

    async fn list_provider_catalog_endpoints_by_ids(
        &self,
        ids: &[String],
    ) -> Result<Vec<StoredProviderCatalogEndpoint>, DataLayerError>;

    async fn list_provider_catalog_keys_by_ids(
        &self,
        ids: &[String],
    ) -> Result<Vec<StoredProviderCatalogKey>, DataLayerError>;
}

pub async fn read_provider_transport_snapshot(
    state: &dyn ProviderTransportSnapshotSource,
    provider_id: &str,
    endpoint_id: &str,
    key_id: &str,
) -> Result<Option<GatewayProviderTransportSnapshot>, DataLayerError> {
    let Some(encryption_key) = state.encryption_key() else {
        return Ok(None);
    };
    let fallback_encryption_keys = fallback_encryption_keys(encryption_key);

    // These reads are independent. Running them together avoids three
    // sequential pool round trips when a transport snapshot is cold or being
    // refreshed for a burst of keys.
    let provider_ids = [provider_id.to_string()];
    let endpoint_ids = [endpoint_id.to_string()];
    let key_ids = [key_id.to_string()];
    let (providers, endpoints, keys) = tokio::try_join!(
        state.list_provider_catalog_providers_by_ids(&provider_ids),
        state.list_provider_catalog_endpoints_by_ids(&endpoint_ids),
        state.list_provider_catalog_keys_by_ids(&key_ids),
    )?;

    let Some(provider) = providers.into_iter().next() else {
        return Ok(None);
    };
    let Some(endpoint) = endpoints.into_iter().next() else {
        return Ok(None);
    };
    let Some(key) = keys.into_iter().next() else {
        return Ok(None);
    };

    if endpoint.provider_id != provider.id {
        return Err(DataLayerError::UnexpectedValue(format!(
            "provider_endpoints.provider_id mismatch: expected {}, got {}",
            provider.id, endpoint.provider_id
        )));
    }
    if key.provider_id != provider.id {
        return Err(DataLayerError::UnexpectedValue(format!(
            "provider_api_keys.provider_id mismatch: expected {}, got {}",
            provider.id, key.provider_id
        )));
    }

    let provider = map_provider(provider);
    let mut endpoint = map_endpoint(endpoint);
    let mut key = map_key(key, encryption_key, &fallback_encryption_keys)?;

    if let LocalAuthConfigAbsorption::Absorbed {
        base_url,
        header_rules,
        custom_path,
    } = absorb_local_auth_config_safe_subset(
        &endpoint.base_url,
        endpoint.header_rules.clone(),
        endpoint.custom_path.clone(),
        key.decrypted_auth_config.as_deref(),
    ) {
        endpoint.base_url = base_url;
        endpoint.header_rules = header_rules;
        endpoint.custom_path = custom_path;
        key.decrypted_auth_config = None;
    }

    Ok(Some(GatewayProviderTransportSnapshot {
        provider,
        endpoint,
        key,
    }))
}

#[cfg(test)]
mod tests;
