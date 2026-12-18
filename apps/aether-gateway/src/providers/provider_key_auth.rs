use aether_data_contracts::repository::provider_catalog::{
    StoredProviderCatalogEndpoint, StoredProviderCatalogKey,
};
use aether_provider_transport::provider_types::{
    fixed_provider_key_inherits_api_formats, provider_type_is_fixed,
};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProviderKeyCredentialKind {
    RawSecret,
    OAuthSession,
    ServiceAccount,
}

impl ProviderKeyCredentialKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::RawSecret => "raw_secret",
            Self::OAuthSession => "oauth_session",
            Self::ServiceAccount => "service_account",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProviderKeyRuntimeAuthKind {
    ApiKey,
    Bearer,
    ServiceAccount,
    Mixed,
    Unknown,
}

impl ProviderKeyRuntimeAuthKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ApiKey => "api_key",
            Self::Bearer => "bearer",
            Self::ServiceAccount => "service_account",
            Self::Mixed => "mixed",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProviderKeyAuthSemantics {
    credential_kind: ProviderKeyCredentialKind,
    runtime_auth_kind: ProviderKeyRuntimeAuthKind,
    oauth_managed: bool,
    can_refresh_oauth: bool,
}

impl ProviderKeyAuthSemantics {
    pub(crate) const fn credential_kind(self) -> ProviderKeyCredentialKind {
        self.credential_kind
    }

    pub(crate) const fn runtime_auth_kind(self) -> ProviderKeyRuntimeAuthKind {
        self.runtime_auth_kind
    }

    pub(crate) const fn oauth_managed(self) -> bool {
        self.oauth_managed
    }

    pub(crate) const fn can_refresh_oauth(self) -> bool {
        self.can_refresh_oauth
    }

    pub(crate) const fn can_export_oauth(self) -> bool {
        self.oauth_managed
    }

    pub(crate) const fn can_edit_oauth(self) -> bool {
        self.oauth_managed
    }

    pub(crate) const fn can_show_oauth_metadata(self) -> bool {
        self.oauth_managed
    }
}

pub(crate) fn provider_key_can_refresh_oauth(
    auth_semantics: ProviderKeyAuthSemantics,
    provider_type: &str,
    auth_config: Option<&Map<String, Value>>,
) -> bool {
    auth_semantics.can_refresh_oauth()
        && (provider_key_auth_config_is_agent_identity(provider_type, auth_config)
            || auth_config.is_some_and(|config| {
                ["refresh_token", "refreshToken"].iter().any(|field| {
                    config
                        .get(*field)
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .is_some_and(|value| !value.is_empty())
                })
            }))
}

pub(crate) fn provider_key_can_export_oauth(
    auth_semantics: ProviderKeyAuthSemantics,
    provider_type: &str,
    auth_config: Option<&Map<String, Value>>,
) -> bool {
    auth_semantics.can_export_oauth()
        && !provider_key_auth_config_is_agent_identity(provider_type, auth_config)
}

pub(crate) fn provider_key_auth_config_uses_header_authorization(
    auth_config: Option<&Map<String, Value>>,
) -> bool {
    auth_config
        .and_then(|config| config.get("headers"))
        .and_then(Value::as_object)
        .is_some_and(|headers| {
            headers.iter().any(|(key, value)| {
                key.trim().eq_ignore_ascii_case("authorization")
                    && value
                        .as_str()
                        .map(str::trim)
                        .is_some_and(|value| !value.is_empty())
            })
        })
}

/// Returns whether a Codex key uses the registered Agent Identity credential shape.
///
/// The key itself remains `auth_type = oauth` so it can use the existing OAuth
/// pipeline. Keep this as an explicit server-side classification rather than
/// making the frontend infer it from refresh capabilities.
pub(crate) fn provider_key_auth_config_is_agent_identity(
    provider_type: &str,
    auth_config: Option<&Map<String, Value>>,
) -> bool {
    provider_type.trim().eq_ignore_ascii_case("codex")
        && auth_config.is_some_and(|config| {
            aether_provider_transport::is_codex_agent_identity_auth_config_value(&Value::Object(
                config.clone(),
            ))
        })
}

fn normalized_auth_type(key: &StoredProviderCatalogKey) -> String {
    key.auth_type.trim().to_ascii_lowercase()
}

fn key_has_auth_config(key: &StoredProviderCatalogKey) -> bool {
    key.encrypted_auth_config
        .as_deref()
        .map(str::trim)
        .is_some_and(|value| !value.is_empty())
}

fn key_has_auth_type_overrides(key: &StoredProviderCatalogKey) -> bool {
    key.auth_type_by_format
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .is_some_and(|items| !items.is_empty())
}

fn provider_uses_bearer_oauth_runtime(provider_type: &str) -> bool {
    matches!(
        provider_type.trim().to_ascii_lowercase().as_str(),
        "claude_code"
            | "codex"
            | "chatgpt_web"
            | "gemini_cli"
            | "antigravity"
            | "kiro"
            | "windsurf"
            | "xai"
    )
}

fn provider_uses_grok_session_runtime(provider_type: &str) -> bool {
    provider_type.trim().eq_ignore_ascii_case("grok")
}

fn provider_key_is_legacy_kiro_oauth_session(
    key: &StoredProviderCatalogKey,
    provider_type: &str,
    auth_type: &str,
) -> bool {
    provider_type.trim().eq_ignore_ascii_case("kiro")
        && auth_type.eq_ignore_ascii_case("bearer")
        && key_has_auth_config(key)
}

pub(crate) fn provider_key_auth_semantics(
    key: &StoredProviderCatalogKey,
    provider_type: &str,
) -> ProviderKeyAuthSemantics {
    let auth_type = normalized_auth_type(key);
    let oauth_managed = auth_type == "oauth"
        || provider_key_is_legacy_kiro_oauth_session(key, provider_type, &auth_type)
        || (provider_uses_grok_session_runtime(provider_type) && key_has_auth_config(key));
    let credential_kind = if oauth_managed {
        ProviderKeyCredentialKind::OAuthSession
    } else if matches!(auth_type.as_str(), "service_account" | "vertex_ai") {
        ProviderKeyCredentialKind::ServiceAccount
    } else {
        ProviderKeyCredentialKind::RawSecret
    };

    let runtime_auth_kind = match credential_kind {
        ProviderKeyCredentialKind::OAuthSession => {
            if provider_uses_bearer_oauth_runtime(provider_type) {
                ProviderKeyRuntimeAuthKind::Bearer
            } else if provider_uses_grok_session_runtime(provider_type) {
                ProviderKeyRuntimeAuthKind::Unknown
            } else {
                ProviderKeyRuntimeAuthKind::Unknown
            }
        }
        ProviderKeyCredentialKind::ServiceAccount => ProviderKeyRuntimeAuthKind::ServiceAccount,
        ProviderKeyCredentialKind::RawSecret => {
            if key_has_auth_type_overrides(key) {
                ProviderKeyRuntimeAuthKind::Mixed
            } else {
                match auth_type.as_str() {
                    "bearer" => ProviderKeyRuntimeAuthKind::Bearer,
                    "api_key" => ProviderKeyRuntimeAuthKind::ApiKey,
                    _ => ProviderKeyRuntimeAuthKind::Unknown,
                }
            }
        }
    };

    let provider_type_normalized = provider_type.trim().to_ascii_lowercase();
    ProviderKeyAuthSemantics {
        credential_kind,
        runtime_auth_kind,
        oauth_managed,
        can_refresh_oauth: oauth_managed && provider_type_normalized != "windsurf",
    }
}

pub(crate) fn provider_key_is_oauth_managed(
    key: &StoredProviderCatalogKey,
    provider_type: &str,
) -> bool {
    provider_key_auth_semantics(key, provider_type).oauth_managed()
}

pub(crate) fn provider_key_configured_api_formats(key: &StoredProviderCatalogKey) -> Vec<String> {
    let mut seen = BTreeSet::new();
    key.api_formats
        .as_ref()
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(crate::execution::serving::normalize_api_format_alias)
                .filter(|value| seen.insert(value.clone()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

pub(crate) fn provider_active_api_formats(
    endpoints: &[StoredProviderCatalogEndpoint],
) -> Vec<String> {
    let mut formats = Vec::new();
    let mut seen = BTreeSet::new();
    for endpoint in endpoints.iter().filter(|endpoint| endpoint.is_active) {
        let api_format =
            crate::execution::serving::normalize_api_format_alias(&endpoint.api_format);
        if api_format.is_empty() || !seen.insert(api_format.clone()) {
            continue;
        }
        formats.push(api_format);
    }
    formats
}

pub(crate) fn provider_key_inherits_provider_api_formats(
    key: &StoredProviderCatalogKey,
    provider_type: &str,
) -> bool {
    fixed_provider_key_inherits_api_formats(
        provider_type,
        &key.auth_type,
        key.encrypted_auth_config.as_deref(),
    )
}

pub(crate) fn provider_key_effective_api_formats(
    key: &StoredProviderCatalogKey,
    provider_type: &str,
    endpoints: &[StoredProviderCatalogEndpoint],
) -> Vec<String> {
    if provider_key_inherits_provider_api_formats(key, provider_type) {
        provider_active_api_formats(endpoints)
    } else {
        provider_key_configured_api_formats(key)
    }
}

#[cfg(test)]
mod tests;
