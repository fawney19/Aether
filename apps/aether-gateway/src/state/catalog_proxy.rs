use aether_admin::provider::redaction::{
    admin_json_field_has_contextual_secrets, admin_json_field_is_sensitive,
    admin_proxy_credential_field, AdminProxyCredentialField,
};
use aether_crypto::looks_like_python_fernet_ciphertext;
use aether_data_contracts::repository::provider_catalog::{
    ProviderCatalogProxyCasUpdate, StoredProviderCatalogEndpoint, StoredProviderCatalogKey,
    StoredProviderCatalogProvider,
};
use http::StatusCode;
use percent_encoding::percent_decode_str;
use serde_json::{Map, Value};
use url::Url;

use super::AppState;
use crate::api::handlers::shared::{
    open_runtime_secret_payload, runtime_secret_payload_is_sealed, seal_runtime_secret_payload,
};
use crate::GatewayError;

const PROVIDER_PROXY_USERNAME_PURPOSE: &str = "provider-catalog-provider-proxy-username";
const PROVIDER_PROXY_PASSWORD_PURPOSE: &str = "provider-catalog-provider-proxy-password";
const ENDPOINT_PROXY_USERNAME_PURPOSE: &str = "provider-catalog-endpoint-proxy-username";
const ENDPOINT_PROXY_PASSWORD_PURPOSE: &str = "provider-catalog-endpoint-proxy-password";
const KEY_PROXY_USERNAME_PURPOSE: &str = "provider-catalog-key-proxy-username";
const KEY_PROXY_PASSWORD_PURPOSE: &str = "provider-catalog-key-proxy-password";
const CATALOG_PROXY_SECRET_V2_PREFIX: &str = "aether-provider-catalog-proxy-secret-v2:";
const CATALOG_PROXY_BOUND_PURPOSE_VERSION: &str = "provider-catalog-proxy-credential-v2";
const CATALOG_PROXY_MIGRATION_RETRIES: usize = 8;

#[derive(Debug, Clone, Copy)]
enum CatalogProxyScope {
    Provider,
    Endpoint,
    Key,
}

impl CatalogProxyScope {
    fn label(self) -> &'static str {
        match self {
            Self::Provider => "provider",
            Self::Endpoint => "endpoint",
            Self::Key => "key",
        }
    }

    fn username_purpose(self) -> &'static str {
        match self {
            Self::Provider => PROVIDER_PROXY_USERNAME_PURPOSE,
            Self::Endpoint => ENDPOINT_PROXY_USERNAME_PURPOSE,
            Self::Key => KEY_PROXY_USERNAME_PURPOSE,
        }
    }

    fn password_purpose(self) -> &'static str {
        match self {
            Self::Provider => PROVIDER_PROXY_PASSWORD_PURPOSE,
            Self::Endpoint => ENDPOINT_PROXY_PASSWORD_PURPOSE,
            Self::Key => KEY_PROXY_PASSWORD_PURPOSE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CatalogProxySource {
    Incoming,
    Stored,
}

struct CatalogProxyProjection {
    runtime: Option<Value>,
    protected: Option<Value>,
    migration_required: bool,
}

struct CatalogProxyCredential {
    plaintext: String,
    protected: String,
    migration_required: bool,
}

impl AppState {
    pub(super) fn protect_provider_catalog_provider(
        &self,
        provider: &StoredProviderCatalogProvider,
    ) -> Result<StoredProviderCatalogProvider, GatewayError> {
        let mut protected = provider.clone();
        protected.proxy = self.protect_catalog_proxy(
            CatalogProxyScope::Provider,
            &provider.id,
            provider.proxy.as_ref(),
        )?;
        Ok(protected)
    }

    pub(super) fn protect_provider_catalog_endpoint(
        &self,
        endpoint: &StoredProviderCatalogEndpoint,
    ) -> Result<StoredProviderCatalogEndpoint, GatewayError> {
        let mut protected = endpoint.clone();
        protected.proxy = self.protect_catalog_proxy(
            CatalogProxyScope::Endpoint,
            &endpoint.id,
            endpoint.proxy.as_ref(),
        )?;
        Ok(protected)
    }

    pub(super) fn protect_provider_catalog_key(
        &self,
        key: &StoredProviderCatalogKey,
    ) -> Result<StoredProviderCatalogKey, GatewayError> {
        let mut protected = self.protect_provider_catalog_key_credentials(key)?;
        protected.proxy =
            self.protect_catalog_proxy(CatalogProxyScope::Key, &key.id, key.proxy.as_ref())?;
        Ok(protected)
    }

    pub(super) async fn open_provider_catalog_providers(
        &self,
        providers: Vec<StoredProviderCatalogProvider>,
    ) -> Result<Vec<StoredProviderCatalogProvider>, GatewayError> {
        let mut opened = Vec::with_capacity(providers.len());
        for provider in providers {
            opened.push(self.open_provider_catalog_provider(provider).await?);
        }
        Ok(opened)
    }

    pub(super) async fn open_provider_catalog_endpoints(
        &self,
        endpoints: Vec<StoredProviderCatalogEndpoint>,
    ) -> Result<Vec<StoredProviderCatalogEndpoint>, GatewayError> {
        let mut opened = Vec::with_capacity(endpoints.len());
        for endpoint in endpoints {
            opened.push(self.open_provider_catalog_endpoint(endpoint).await?);
        }
        Ok(opened)
    }

    pub(super) async fn open_provider_catalog_keys(
        &self,
        keys: Vec<StoredProviderCatalogKey>,
    ) -> Result<Vec<StoredProviderCatalogKey>, GatewayError> {
        let mut opened = Vec::with_capacity(keys.len());
        for key in keys {
            opened.push(self.open_provider_catalog_key(key).await?);
        }
        Ok(opened)
    }

    pub(super) async fn open_provider_catalog_provider(
        &self,
        mut provider: StoredProviderCatalogProvider,
    ) -> Result<StoredProviderCatalogProvider, GatewayError> {
        for _ in 0..CATALOG_PROXY_MIGRATION_RETRIES {
            let projection = self.project_catalog_proxy(
                CatalogProxyScope::Provider,
                &provider.id,
                provider.proxy.as_ref(),
                CatalogProxySource::Stored,
            )?;
            if !projection.migration_required {
                provider.proxy = projection.runtime;
                return Ok(provider);
            }
            self.require_catalog_proxy_migration_writer(CatalogProxyScope::Provider)?;
            let update = ProviderCatalogProxyCasUpdate {
                record_id: provider.id.clone(),
                expected_proxy: provider.proxy.clone(),
                proxy: projection.protected,
            };
            if self
                .data
                .compare_and_swap_provider_catalog_provider_proxy(&update)
                .await
                .map_err(|err| GatewayError::Internal(err.to_string()))?
            {
                provider.proxy = projection.runtime;
                return Ok(provider);
            }
            provider = self
                .data
                .list_provider_catalog_providers_by_ids(std::slice::from_ref(&provider.id))
                .await
                .map_err(|err| GatewayError::Internal(err.to_string()))?
                .into_iter()
                .next()
                .ok_or_else(|| {
                    catalog_proxy_migration_changed_error(CatalogProxyScope::Provider)
                })?;
        }
        Err(catalog_proxy_migration_unstable_error(
            CatalogProxyScope::Provider,
        ))
    }

    pub(super) async fn open_provider_catalog_endpoint(
        &self,
        mut endpoint: StoredProviderCatalogEndpoint,
    ) -> Result<StoredProviderCatalogEndpoint, GatewayError> {
        for _ in 0..CATALOG_PROXY_MIGRATION_RETRIES {
            let projection = self.project_catalog_proxy(
                CatalogProxyScope::Endpoint,
                &endpoint.id,
                endpoint.proxy.as_ref(),
                CatalogProxySource::Stored,
            )?;
            if !projection.migration_required {
                endpoint.proxy = projection.runtime;
                return Ok(endpoint);
            }
            self.require_catalog_proxy_migration_writer(CatalogProxyScope::Endpoint)?;
            let update = ProviderCatalogProxyCasUpdate {
                record_id: endpoint.id.clone(),
                expected_proxy: endpoint.proxy.clone(),
                proxy: projection.protected,
            };
            if self
                .data
                .compare_and_swap_provider_catalog_endpoint_proxy(&update)
                .await
                .map_err(|err| GatewayError::Internal(err.to_string()))?
            {
                endpoint.proxy = projection.runtime;
                return Ok(endpoint);
            }
            endpoint = self
                .data
                .list_provider_catalog_endpoints_by_ids(std::slice::from_ref(&endpoint.id))
                .await
                .map_err(|err| GatewayError::Internal(err.to_string()))?
                .into_iter()
                .next()
                .ok_or_else(|| {
                    catalog_proxy_migration_changed_error(CatalogProxyScope::Endpoint)
                })?;
        }
        Err(catalog_proxy_migration_unstable_error(
            CatalogProxyScope::Endpoint,
        ))
    }

    pub(super) async fn open_provider_catalog_key(
        &self,
        mut key: StoredProviderCatalogKey,
    ) -> Result<StoredProviderCatalogKey, GatewayError> {
        let initial_provider_id = key.provider_id.clone();
        for _ in 0..CATALOG_PROXY_MIGRATION_RETRIES {
            if !self
                .open_provider_catalog_key_credentials_once(&mut key)
                .await?
            {
                key = self
                    .data
                    .list_provider_catalog_keys_by_ids_strong(std::slice::from_ref(&key.id))
                    .await
                    .map_err(|err| GatewayError::Internal(err.to_string()))?
                    .into_iter()
                    .next()
                    .ok_or_else(|| catalog_proxy_migration_changed_error(CatalogProxyScope::Key))?;
                if key.provider_id != initial_provider_id {
                    return Err(GatewayError::Internal(
                        "provider catalog key provider binding changed during credential migration"
                            .to_string(),
                    ));
                }
                continue;
            }
            let projection = self.project_catalog_proxy(
                CatalogProxyScope::Key,
                &key.id,
                key.proxy.as_ref(),
                CatalogProxySource::Stored,
            )?;
            if !projection.migration_required {
                key.proxy = projection.runtime;
                return Ok(key);
            }
            self.require_catalog_proxy_migration_writer(CatalogProxyScope::Key)?;
            let update = ProviderCatalogProxyCasUpdate {
                record_id: key.id.clone(),
                expected_proxy: key.proxy.clone(),
                proxy: projection.protected,
            };
            if self
                .data
                .compare_and_swap_provider_catalog_key_proxy(&update)
                .await
                .map_err(|err| GatewayError::Internal(err.to_string()))?
            {
                key.proxy = projection.runtime;
                return Ok(key);
            }
            key = self
                .data
                .list_provider_catalog_keys_by_ids_strong(std::slice::from_ref(&key.id))
                .await
                .map_err(|err| GatewayError::Internal(err.to_string()))?
                .into_iter()
                .next()
                .ok_or_else(|| catalog_proxy_migration_changed_error(CatalogProxyScope::Key))?;
            if key.provider_id != initial_provider_id {
                return Err(GatewayError::Internal(
                    "provider catalog key provider binding changed during proxy migration"
                        .to_string(),
                ));
            }
        }
        Err(catalog_proxy_migration_unstable_error(
            CatalogProxyScope::Key,
        ))
    }

    pub(super) async fn open_provider_transport_snapshot_once(
        &self,
        snapshot: &mut crate::provider_transport::GatewayProviderTransportSnapshot,
    ) -> Result<bool, GatewayError> {
        let Some(mut stored_key) = self
            .data
            .list_provider_catalog_keys_by_ids_strong(std::slice::from_ref(&snapshot.key.id))
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))?
            .into_iter()
            .next()
        else {
            return Ok(false);
        };
        if stored_key.provider_id != snapshot.provider.id
            || stored_key.provider_id != snapshot.key.provider_id
        {
            return Ok(false);
        }
        if !self
            .open_provider_catalog_key_credentials_once(&mut stored_key)
            .await?
        {
            return Ok(false);
        }

        let provider = self.project_catalog_proxy(
            CatalogProxyScope::Provider,
            &snapshot.provider.id,
            snapshot.provider.proxy.as_ref(),
            CatalogProxySource::Stored,
        )?;
        if provider.migration_required {
            self.require_catalog_proxy_migration_writer(CatalogProxyScope::Provider)?;
            if !self
                .data
                .compare_and_swap_provider_catalog_provider_proxy(&ProviderCatalogProxyCasUpdate {
                    record_id: snapshot.provider.id.clone(),
                    expected_proxy: snapshot.provider.proxy.clone(),
                    proxy: provider.protected,
                })
                .await
                .map_err(|err| GatewayError::Internal(err.to_string()))?
            {
                return Ok(false);
            }
        }
        snapshot.provider.proxy = provider.runtime;

        let endpoint = self.project_catalog_proxy(
            CatalogProxyScope::Endpoint,
            &snapshot.endpoint.id,
            snapshot.endpoint.proxy.as_ref(),
            CatalogProxySource::Stored,
        )?;
        if endpoint.migration_required {
            self.require_catalog_proxy_migration_writer(CatalogProxyScope::Endpoint)?;
            if !self
                .data
                .compare_and_swap_provider_catalog_endpoint_proxy(&ProviderCatalogProxyCasUpdate {
                    record_id: snapshot.endpoint.id.clone(),
                    expected_proxy: snapshot.endpoint.proxy.clone(),
                    proxy: endpoint.protected,
                })
                .await
                .map_err(|err| GatewayError::Internal(err.to_string()))?
            {
                return Ok(false);
            }
        }
        snapshot.endpoint.proxy = endpoint.runtime;

        let key = self.project_catalog_proxy(
            CatalogProxyScope::Key,
            &snapshot.key.id,
            snapshot.key.proxy.as_ref(),
            CatalogProxySource::Stored,
        )?;
        if key.migration_required {
            self.require_catalog_proxy_migration_writer(CatalogProxyScope::Key)?;
            if !self
                .data
                .compare_and_swap_provider_catalog_key_proxy(&ProviderCatalogProxyCasUpdate {
                    record_id: snapshot.key.id.clone(),
                    expected_proxy: snapshot.key.proxy.clone(),
                    proxy: key.protected,
                })
                .await
                .map_err(|err| GatewayError::Internal(err.to_string()))?
            {
                return Ok(false);
            }
        }
        snapshot.key.proxy = key.runtime;
        Ok(true)
    }

    fn require_catalog_proxy_migration_writer(
        &self,
        scope: CatalogProxyScope,
    ) -> Result<(), GatewayError> {
        if self.has_provider_catalog_data_writer() {
            Ok(())
        } else {
            Err(GatewayError::Internal(format!(
                "stored {} proxy credentials require migration but the catalog writer is unavailable",
                scope.label()
            )))
        }
    }

    fn protect_catalog_proxy(
        &self,
        scope: CatalogProxyScope,
        record_id: &str,
        proxy: Option<&Value>,
    ) -> Result<Option<Value>, GatewayError> {
        self.project_catalog_proxy(scope, record_id, proxy, CatalogProxySource::Incoming)
            .map(|projection| projection.protected)
    }

    fn project_catalog_proxy(
        &self,
        scope: CatalogProxyScope,
        record_id: &str,
        proxy: Option<&Value>,
        source: CatalogProxySource,
    ) -> Result<CatalogProxyProjection, GatewayError> {
        let Some(proxy) = proxy else {
            return Ok(CatalogProxyProjection {
                runtime: None,
                protected: None,
                migration_required: false,
            });
        };
        if proxy.is_null() {
            return Ok(CatalogProxyProjection {
                runtime: None,
                protected: None,
                migration_required: source == CatalogProxySource::Stored,
            });
        }

        let proxy_was_string = proxy.is_string();
        let mut object = match proxy {
            Value::Object(object) => object.clone(),
            Value::String(url) => {
                Map::from_iter([("url".to_string(), Value::String(url.to_string()))])
            }
            _ => return Err(catalog_proxy_representation_error(scope, source)),
        };

        let mut raw_usernames = Vec::new();
        let mut raw_passwords = Vec::new();
        let mut migration_required = scrub_catalog_proxy_sensitive_fields(
            scope,
            source,
            &mut object,
            true,
            &mut raw_usernames,
            &mut raw_passwords,
        )?;

        let mut normalized_url = None;
        let mut url_username = None;
        let mut url_password = None;
        let url_keys = object
            .keys()
            .filter(|key| matches!(compact_catalog_proxy_key(key).as_str(), "url" | "proxyurl"))
            .cloned()
            .collect::<Vec<_>>();
        for key in url_keys {
            let value = object
                .remove(&key)
                .expect("catalog proxy URL key should still exist");
            if value.is_null() {
                migration_required |= source == CatalogProxySource::Stored;
                continue;
            }
            let Some(raw_url) = value.as_str() else {
                return Err(catalog_proxy_url_error(scope, source));
            };
            let (candidate_url, username, password) =
                parse_catalog_proxy_url(scope, source, raw_url)?;
            merge_catalog_proxy_url(scope, source, &mut normalized_url, candidate_url.clone())?;
            merge_catalog_proxy_url_credential(
                scope,
                source,
                "username",
                &mut url_username,
                username,
            )?;
            merge_catalog_proxy_url_credential(
                scope,
                source,
                "password",
                &mut url_password,
                password,
            )?;
            if key != "url"
                || (candidate_url != raw_url
                    && (!proxy_was_string || stored_catalog_proxy_url_requires_cleanup(raw_url)))
            {
                migration_required |= source == CatalogProxySource::Stored;
            }
        }
        if let Some(url) = normalized_url {
            object.insert("url".to_string(), Value::String(url));
        }

        let mut explicit_username = None;
        for value in raw_usernames {
            let candidate = self.catalog_proxy_credential(
                scope,
                record_id,
                source,
                "username",
                Some(&value),
                scope.username_purpose(),
            )?;
            merge_catalog_proxy_explicit_credential(
                scope,
                source,
                "username",
                &mut explicit_username,
                candidate,
            )?;
        }
        let mut explicit_password = None;
        for value in raw_passwords {
            let candidate = self.catalog_proxy_credential(
                scope,
                record_id,
                source,
                "password",
                Some(&value),
                scope.password_purpose(),
            )?;
            merge_catalog_proxy_explicit_credential(
                scope,
                source,
                "password",
                &mut explicit_password,
                candidate,
            )?;
        }

        let username = merge_catalog_proxy_credential(
            scope,
            record_id,
            source,
            "username",
            explicit_username,
            url_username,
            self,
        )?;
        let password = merge_catalog_proxy_credential(
            scope,
            record_id,
            source,
            "password",
            explicit_password,
            url_password,
            self,
        )?;

        let mut runtime = object.clone();
        let mut protected = object;

        migration_required |= apply_catalog_proxy_credential(
            source,
            "username",
            username,
            &mut runtime,
            &mut protected,
        );
        migration_required |= apply_catalog_proxy_credential(
            source,
            "password",
            password,
            &mut runtime,
            &mut protected,
        );

        Ok(CatalogProxyProjection {
            runtime: Some(Value::Object(runtime)),
            protected: Some(Value::Object(protected)),
            migration_required,
        })
    }

    fn catalog_proxy_credential(
        &self,
        scope: CatalogProxyScope,
        record_id: &str,
        source: CatalogProxySource,
        field: &'static str,
        value: Option<&Value>,
        legacy_purpose: &'static str,
    ) -> Result<Option<CatalogProxyCredential>, GatewayError> {
        let Some(value) = value else {
            return Ok(None);
        };
        if value.is_null() {
            return Ok(Some(CatalogProxyCredential {
                plaintext: String::new(),
                protected: String::new(),
                migration_required: source == CatalogProxySource::Stored,
            }));
        }
        let Some(value) = value.as_str() else {
            return Err(catalog_proxy_credential_error(scope, source, field));
        };
        if value.contains('\0') {
            return Err(match source {
                CatalogProxySource::Incoming => {
                    catalog_proxy_credential_error(scope, source, field)
                }
                CatalogProxySource::Stored => catalog_proxy_storage_error(scope),
            });
        }
        if value.is_empty() {
            return Ok(Some(CatalogProxyCredential {
                plaintext: String::new(),
                protected: String::new(),
                migration_required: source == CatalogProxySource::Stored,
            }));
        }

        if source == CatalogProxySource::Stored && catalog_proxy_secret_is_v2(value) {
            let plaintext = open_catalog_proxy_secret_v2(self, scope, record_id, field, value)
                .ok_or_else(|| catalog_proxy_storage_error(scope))?;
            return Ok(Some(CatalogProxyCredential {
                plaintext,
                protected: value.to_string(),
                migration_required: false,
            }));
        }
        if source == CatalogProxySource::Stored && runtime_secret_payload_is_sealed(value) {
            let plaintext = open_runtime_secret_payload(self, legacy_purpose, value)
                .ok_or_else(|| catalog_proxy_storage_error(scope))?;
            let protected = seal_catalog_proxy_secret_v2(self, scope, record_id, field, &plaintext)
                .ok_or_else(|| catalog_proxy_encryption_error(scope))?;
            return Ok(Some(CatalogProxyCredential {
                plaintext,
                protected,
                migration_required: true,
            }));
        }
        if catalog_proxy_secret_is_v2(value)
            || runtime_secret_payload_is_sealed(value)
            || value.starts_with("aether-")
            || looks_like_python_fernet_ciphertext(value)
        {
            return Err(match source {
                CatalogProxySource::Incoming => {
                    catalog_proxy_credential_error(scope, source, field)
                }
                CatalogProxySource::Stored => catalog_proxy_storage_error(scope),
            });
        }

        let protected = seal_catalog_proxy_secret_v2(self, scope, record_id, field, value)
            .ok_or_else(|| catalog_proxy_encryption_error(scope))?;
        Ok(Some(CatalogProxyCredential {
            plaintext: value.to_string(),
            protected,
            migration_required: source == CatalogProxySource::Stored,
        }))
    }
}

fn catalog_proxy_secret_is_v2(value: &str) -> bool {
    value.starts_with(CATALOG_PROXY_SECRET_V2_PREFIX)
}

fn catalog_proxy_bound_purpose(scope: CatalogProxyScope, record_id: &str, field: &str) -> String {
    format!(
        "{CATALOG_PROXY_BOUND_PURPOSE_VERSION}\0scope={}\0field={field}\0record-id-bytes={}\0{record_id}",
        scope.label(),
        record_id.len()
    )
}

fn seal_catalog_proxy_secret_v2(
    state: &AppState,
    scope: CatalogProxyScope,
    record_id: &str,
    field: &str,
    plaintext: &str,
) -> Option<String> {
    if plaintext.contains('\0') {
        return None;
    }
    let purpose = catalog_proxy_bound_purpose(scope, record_id, field);
    seal_runtime_secret_payload(state, &purpose, plaintext)
        .map(|sealed| format!("{CATALOG_PROXY_SECRET_V2_PREFIX}{sealed}"))
}

fn open_catalog_proxy_secret_v2(
    state: &AppState,
    scope: CatalogProxyScope,
    record_id: &str,
    field: &str,
    stored: &str,
) -> Option<String> {
    // The distinct outer envelope is security-significant: a v2 binding failure
    // must never be retried with the unbound legacy purpose.
    let sealed = stored.strip_prefix(CATALOG_PROXY_SECRET_V2_PREFIX)?;
    let purpose = catalog_proxy_bound_purpose(scope, record_id, field);
    open_runtime_secret_payload(state, &purpose, sealed)
        .filter(|plaintext| !plaintext.contains('\0'))
}

fn scrub_catalog_proxy_sensitive_fields(
    scope: CatalogProxyScope,
    source: CatalogProxySource,
    object: &mut Map<String, Value>,
    at_root: bool,
    usernames: &mut Vec<Value>,
    passwords: &mut Vec<Value>,
) -> Result<bool, GatewayError> {
    let mut changed = false;
    let keys = object.keys().cloned().collect::<Vec<_>>();
    for key in keys {
        let compact_key = compact_catalog_proxy_key(&key);
        if compact_key == "hascredentials" {
            object.remove(&key);
            changed = true;
            continue;
        }

        if let Some(field) = admin_proxy_credential_field(&key) {
            let value = object
                .remove(&key)
                .expect("catalog proxy credential key should still exist");
            let canonical = at_root
                && key
                    == match field {
                        AdminProxyCredentialField::Username => "username",
                        AdminProxyCredentialField::Password => "password",
                    };
            changed |= !canonical || catalog_proxy_sensitive_value_is_unset(&value);
            match field {
                AdminProxyCredentialField::Username => usernames.push(value),
                AdminProxyCredentialField::Password => passwords.push(value),
            }
            continue;
        }

        let is_credential_container = matches!(
            compact_key.as_str(),
            "auth" | "proxyauth" | "credentials" | "proxycredentials"
        );
        if is_credential_container
            && object
                .get(&key)
                .is_some_and(|value| value.is_object() || value.is_array())
        {
            let nested_changed = scrub_catalog_proxy_sensitive_value(
                scope,
                source,
                object
                    .get_mut(&key)
                    .expect("catalog proxy credential container should still exist"),
                usernames,
                passwords,
            )?;
            changed |= nested_changed;
            let is_empty = object.get(&key).is_some_and(|value| match value {
                Value::Object(value) => value.is_empty(),
                Value::Array(value) => value.is_empty(),
                _ => false,
            });
            if is_empty {
                object.remove(&key);
                changed = true;
                continue;
            }
        }

        let value = object
            .get(&key)
            .expect("catalog proxy field should still exist");
        let is_root_proxy_url = at_root && matches!(compact_key.as_str(), "url" | "proxyurl");
        if !is_root_proxy_url && admin_json_field_has_contextual_secrets(&key, value) {
            return Err(catalog_proxy_unsupported_sensitive_error(
                scope, source, &key,
            ));
        }
        if admin_json_field_is_sensitive(&key, value) {
            if catalog_proxy_sensitive_value_is_unset(value) {
                object.remove(&key);
                changed = true;
                continue;
            }
            return Err(catalog_proxy_unsupported_sensitive_error(
                scope, source, &key,
            ));
        }

        changed |= scrub_catalog_proxy_sensitive_value(
            scope,
            source,
            object
                .get_mut(&key)
                .expect("catalog proxy nested field should still exist"),
            usernames,
            passwords,
        )?;
    }
    Ok(changed && source == CatalogProxySource::Stored)
}

fn scrub_catalog_proxy_sensitive_value(
    scope: CatalogProxyScope,
    source: CatalogProxySource,
    value: &mut Value,
    usernames: &mut Vec<Value>,
    passwords: &mut Vec<Value>,
) -> Result<bool, GatewayError> {
    match value {
        Value::Object(object) => {
            scrub_catalog_proxy_sensitive_fields(scope, source, object, false, usernames, passwords)
        }
        Value::Array(values) => {
            let mut changed = false;
            for value in values {
                changed |= scrub_catalog_proxy_sensitive_value(
                    scope, source, value, usernames, passwords,
                )?;
            }
            Ok(changed)
        }
        _ => Ok(false),
    }
}

fn catalog_proxy_sensitive_value_is_unset(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(value) => value.is_empty(),
        Value::Array(value) => value.is_empty(),
        Value::Object(value) => value.is_empty(),
        _ => false,
    }
}

fn compact_catalog_proxy_key(key: &str) -> String {
    key.chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_lowercase())
        .collect()
}

fn parse_catalog_proxy_url(
    scope: CatalogProxyScope,
    source: CatalogProxySource,
    raw_url: &str,
) -> Result<(String, Option<String>, Option<String>), GatewayError> {
    let raw_url = raw_url.trim();
    let mut parsed = Url::parse(raw_url).map_err(|_| catalog_proxy_url_error(scope, source))?;
    if !matches!(parsed.scheme(), "http" | "https" | "socks5" | "socks5h")
        || parsed.host_str().is_none()
    {
        return Err(catalog_proxy_url_error(scope, source));
    }

    let has_non_root_path = !matches!(parsed.path(), "" | "/");
    let has_disallowed_components =
        has_non_root_path || parsed.query().is_some() || parsed.fragment().is_some();
    if has_disallowed_components && source == CatalogProxySource::Incoming {
        return Err(catalog_proxy_url_error(scope, source));
    }

    let username = (!parsed.username().is_empty() || parsed.password().is_some())
        .then(|| decode_catalog_proxy_userinfo(scope, source, parsed.username()))
        .transpose()?;
    let password = parsed
        .password()
        .map(|value| decode_catalog_proxy_userinfo(scope, source, value))
        .transpose()?
        .filter(|value| !value.is_empty());
    if username.is_some() || parsed.password().is_some() {
        parsed
            .set_username("")
            .map_err(|_| catalog_proxy_url_error(scope, source))?;
        parsed
            .set_password(None)
            .map_err(|_| catalog_proxy_url_error(scope, source))?;
    }
    parsed.set_path("");
    parsed.set_query(None);
    parsed.set_fragment(None);
    Ok((parsed.to_string(), username, password))
}

fn stored_catalog_proxy_url_requires_cleanup(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return true;
    };
    !parsed.username().is_empty()
        || parsed.password().is_some()
        || !matches!(parsed.path(), "" | "/")
        || parsed.query().is_some()
        || parsed.fragment().is_some()
}

fn merge_catalog_proxy_url(
    scope: CatalogProxyScope,
    source: CatalogProxySource,
    current: &mut Option<String>,
    candidate: String,
) -> Result<(), GatewayError> {
    if current
        .as_ref()
        .is_some_and(|current| current != &candidate)
    {
        return Err(catalog_proxy_ambiguous_url_error(scope, source));
    }
    *current = Some(candidate);
    Ok(())
}

fn decode_catalog_proxy_userinfo(
    scope: CatalogProxyScope,
    source: CatalogProxySource,
    value: &str,
) -> Result<String, GatewayError> {
    percent_decode_str(value)
        .decode_utf8()
        .map(|value| value.into_owned())
        .map_err(|_| catalog_proxy_url_error(scope, source))
}

fn merge_catalog_proxy_url_credential(
    scope: CatalogProxyScope,
    source: CatalogProxySource,
    field: &'static str,
    current: &mut Option<String>,
    candidate: Option<String>,
) -> Result<(), GatewayError> {
    let Some(candidate) = candidate else {
        return Ok(());
    };
    if current
        .as_ref()
        .is_some_and(|current| current != &candidate)
    {
        return Err(catalog_proxy_ambiguous_credential_error(
            scope, source, field,
        ));
    }
    *current = Some(candidate);
    Ok(())
}

fn merge_catalog_proxy_credential(
    scope: CatalogProxyScope,
    record_id: &str,
    source: CatalogProxySource,
    field: &'static str,
    explicit: Option<CatalogProxyCredential>,
    from_url: Option<String>,
    state: &AppState,
) -> Result<Option<CatalogProxyCredential>, GatewayError> {
    let explicit = explicit.filter(|credential| !credential.plaintext.is_empty());
    if let (Some(explicit), Some(from_url)) = (explicit.as_ref(), from_url.as_ref()) {
        if &explicit.plaintext != from_url {
            return Err(catalog_proxy_ambiguous_credential_error(
                scope, source, field,
            ));
        }
    }
    if explicit.is_some() {
        return Ok(explicit);
    }
    let Some(from_url) = from_url.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if from_url.contains('\0')
        || catalog_proxy_secret_is_v2(&from_url)
        || runtime_secret_payload_is_sealed(&from_url)
        || from_url.starts_with("aether-")
        || looks_like_python_fernet_ciphertext(&from_url)
    {
        return Err(match source {
            CatalogProxySource::Incoming => catalog_proxy_credential_error(scope, source, field),
            CatalogProxySource::Stored => catalog_proxy_storage_error(scope),
        });
    }
    let protected = seal_catalog_proxy_secret_v2(state, scope, record_id, field, &from_url)
        .ok_or_else(|| catalog_proxy_encryption_error(scope))?;
    Ok(Some(CatalogProxyCredential {
        plaintext: from_url,
        protected,
        migration_required: source == CatalogProxySource::Stored,
    }))
}

fn merge_catalog_proxy_explicit_credential(
    scope: CatalogProxyScope,
    source: CatalogProxySource,
    field: &'static str,
    current: &mut Option<CatalogProxyCredential>,
    candidate: Option<CatalogProxyCredential>,
) -> Result<(), GatewayError> {
    let Some(candidate) = candidate.filter(|credential| !credential.plaintext.is_empty()) else {
        return Ok(());
    };
    let Some(existing) = current.as_mut() else {
        *current = Some(candidate);
        return Ok(());
    };
    if existing.plaintext != candidate.plaintext {
        return Err(catalog_proxy_ambiguous_credential_error(
            scope, source, field,
        ));
    }
    existing.migration_required |= candidate.migration_required;
    Ok(())
}

fn apply_catalog_proxy_credential(
    source: CatalogProxySource,
    field: &'static str,
    credential: Option<CatalogProxyCredential>,
    runtime: &mut Map<String, Value>,
    protected: &mut Map<String, Value>,
) -> bool {
    let existing = runtime.contains_key(field) || protected.contains_key(field);
    let Some(credential) = credential else {
        runtime.remove(field);
        protected.remove(field);
        return existing && source == CatalogProxySource::Stored;
    };
    runtime.insert(field.to_string(), Value::String(credential.plaintext));
    protected.insert(field.to_string(), Value::String(credential.protected));
    credential.migration_required
}

fn catalog_proxy_representation_error(
    scope: CatalogProxyScope,
    source: CatalogProxySource,
) -> GatewayError {
    catalog_proxy_error(
        scope,
        source,
        "proxy must be an object, URL string, or null",
    )
}

fn catalog_proxy_url_error(scope: CatalogProxyScope, source: CatalogProxySource) -> GatewayError {
    catalog_proxy_error(
        scope,
        source,
        "proxy URL must be an http, https, socks5, or socks5h origin without path, query, or fragment",
    )
}

fn catalog_proxy_ambiguous_url_error(
    scope: CatalogProxyScope,
    source: CatalogProxySource,
) -> GatewayError {
    catalog_proxy_error(scope, source, "proxy contains conflicting URL fields")
}

fn catalog_proxy_unsupported_sensitive_error(
    scope: CatalogProxyScope,
    source: CatalogProxySource,
    field: &str,
) -> GatewayError {
    catalog_proxy_error(
        scope,
        source,
        &format!("proxy contains unsupported sensitive field {field}"),
    )
}

fn catalog_proxy_credential_error(
    scope: CatalogProxyScope,
    source: CatalogProxySource,
    field: &'static str,
) -> GatewayError {
    catalog_proxy_error(
        scope,
        source,
        &format!("proxy {field} must be gateway-managed plaintext"),
    )
}

fn catalog_proxy_ambiguous_credential_error(
    scope: CatalogProxyScope,
    source: CatalogProxySource,
    field: &'static str,
) -> GatewayError {
    catalog_proxy_error(
        scope,
        source,
        &format!("proxy URL and proxy {field} contain conflicting credentials"),
    )
}

fn catalog_proxy_error(
    scope: CatalogProxyScope,
    source: CatalogProxySource,
    detail: &str,
) -> GatewayError {
    match source {
        CatalogProxySource::Incoming => GatewayError::Client {
            status: StatusCode::BAD_REQUEST,
            message: format!("{} {detail}", scope.label()),
        },
        CatalogProxySource::Stored => catalog_proxy_storage_error(scope),
    }
}

fn catalog_proxy_storage_error(scope: CatalogProxyScope) -> GatewayError {
    GatewayError::Internal(format!(
        "stored {} proxy credentials cannot be decrypted",
        scope.label()
    ))
}

fn catalog_proxy_encryption_error(scope: CatalogProxyScope) -> GatewayError {
    GatewayError::Internal(format!(
        "{} proxy credential encryption is unavailable",
        scope.label()
    ))
}

fn catalog_proxy_migration_changed_error(scope: CatalogProxyScope) -> GatewayError {
    GatewayError::Internal(format!(
        "stored {} proxy changed during credential migration",
        scope.label()
    ))
}

fn catalog_proxy_migration_unstable_error(scope: CatalogProxyScope) -> GatewayError {
    GatewayError::Internal(format!(
        "stored {} proxy credential migration did not stabilize",
        scope.label()
    ))
}

#[cfg(test)]
mod tests;
