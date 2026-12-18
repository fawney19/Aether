use aether_data_contracts::repository::provider_catalog::{
    ProviderCatalogKeyCredentialsCasUpdate, StoredProviderCatalogKey,
};

use super::AppState;
use crate::api::handlers::shared::{
    open_provider_catalog_credential, seal_provider_catalog_credential,
    ProviderCatalogCredentialField, ProviderCatalogCredentialProjection,
};
use crate::GatewayError;

impl AppState {
    pub(super) fn protect_provider_catalog_key_credentials(
        &self,
        key: &StoredProviderCatalogKey,
    ) -> Result<StoredProviderCatalogKey, GatewayError> {
        let mut protected = key.clone();
        protected.encrypted_api_key = self
            .project_provider_catalog_key_credential(
                key,
                ProviderCatalogCredentialField::ApiKey,
                key.encrypted_api_key.as_deref(),
            )?
            .map(|projection| projection.protected);
        protected.encrypted_auth_config = self
            .project_provider_catalog_key_credential(
                key,
                ProviderCatalogCredentialField::AuthConfig,
                key.encrypted_auth_config.as_deref(),
            )?
            .map(|projection| projection.protected);
        Ok(protected)
    }

    pub(super) async fn open_provider_catalog_key_credentials_once(
        &self,
        key: &mut StoredProviderCatalogKey,
    ) -> Result<bool, GatewayError> {
        let observed_api_key = key.encrypted_api_key.clone();
        let observed_auth_config = key.encrypted_auth_config.clone();
        let api_key = self.project_provider_catalog_key_credential(
            key,
            ProviderCatalogCredentialField::ApiKey,
            observed_api_key.as_deref(),
        )?;
        let auth_config = self.project_provider_catalog_key_credential(
            key,
            ProviderCatalogCredentialField::AuthConfig,
            observed_auth_config.as_deref(),
        )?;
        let migration_required = api_key
            .as_ref()
            .is_some_and(|projection| projection.migration_required)
            || auth_config
                .as_ref()
                .is_some_and(|projection| projection.migration_required);
        if !migration_required {
            return Ok(true);
        }
        if !self.has_provider_catalog_data_writer() {
            return Err(provider_catalog_credential_error(
                "stored provider catalog credentials require migration but the catalog writer is unavailable",
            ));
        }

        let protected_api_key = api_key.map(|projection| projection.protected);
        let protected_auth_config = auth_config.map(|projection| projection.protected);
        let updated = self
            .data
            .compare_and_swap_provider_catalog_key_credentials(
                &ProviderCatalogKeyCredentialsCasUpdate {
                    key_id: key.id.clone(),
                    expected_provider_id: key.provider_id.clone(),
                    expected_encrypted_api_key: observed_api_key,
                    expected_encrypted_auth_config: observed_auth_config,
                    encrypted_api_key: protected_api_key.clone(),
                    encrypted_auth_config: protected_auth_config.clone(),
                },
            )
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))?;
        if updated {
            key.encrypted_api_key = protected_api_key;
            key.encrypted_auth_config = protected_auth_config;
        }
        Ok(updated)
    }

    pub(crate) fn decrypt_provider_catalog_key_api_key(
        &self,
        key: &StoredProviderCatalogKey,
    ) -> Result<Option<String>, GatewayError> {
        self.project_provider_catalog_key_credential(
            key,
            ProviderCatalogCredentialField::ApiKey,
            key.encrypted_api_key.as_deref(),
        )
        .map(|projection| projection.map(|projection| projection.plaintext))
    }

    pub(crate) fn decrypt_provider_catalog_key_auth_config(
        &self,
        key: &StoredProviderCatalogKey,
    ) -> Result<Option<String>, GatewayError> {
        self.project_provider_catalog_key_credential(
            key,
            ProviderCatalogCredentialField::AuthConfig,
            key.encrypted_auth_config.as_deref(),
        )
        .map(|projection| projection.map(|projection| projection.plaintext))
    }

    pub(crate) fn seal_provider_catalog_key_api_key(
        &self,
        provider_id: &str,
        key_id: &str,
        plaintext: &str,
    ) -> Result<String, GatewayError> {
        seal_provider_catalog_credential(
            self,
            provider_id,
            key_id,
            ProviderCatalogCredentialField::ApiKey,
            plaintext,
        )
        .map_err(provider_catalog_credential_error)
    }

    pub(crate) fn seal_provider_catalog_key_auth_config(
        &self,
        provider_id: &str,
        key_id: &str,
        plaintext: &str,
    ) -> Result<String, GatewayError> {
        seal_provider_catalog_credential(
            self,
            provider_id,
            key_id,
            ProviderCatalogCredentialField::AuthConfig,
            plaintext,
        )
        .map_err(provider_catalog_credential_error)
    }

    pub(super) fn validate_protected_provider_catalog_key_api_key(
        &self,
        provider_id: &str,
        key_id: &str,
        stored: &str,
    ) -> Result<(), GatewayError> {
        self.validate_protected_provider_catalog_key_credential(
            provider_id,
            key_id,
            ProviderCatalogCredentialField::ApiKey,
            stored,
        )
    }

    pub(super) fn validate_protected_provider_catalog_key_auth_config(
        &self,
        provider_id: &str,
        key_id: &str,
        stored: &str,
    ) -> Result<(), GatewayError> {
        self.validate_protected_provider_catalog_key_credential(
            provider_id,
            key_id,
            ProviderCatalogCredentialField::AuthConfig,
            stored,
        )
    }

    fn validate_protected_provider_catalog_key_credential(
        &self,
        provider_id: &str,
        key_id: &str,
        field: ProviderCatalogCredentialField,
        stored: &str,
    ) -> Result<(), GatewayError> {
        let projection = open_provider_catalog_credential(self, provider_id, key_id, field, stored)
            .map_err(provider_catalog_credential_error)?;
        if projection.migration_required || projection.protected != stored {
            return Err(provider_catalog_credential_error(
                "provider catalog credential write requires a bound v2 ciphertext",
            ));
        }
        Ok(())
    }

    fn project_provider_catalog_key_credential(
        &self,
        key: &StoredProviderCatalogKey,
        field: ProviderCatalogCredentialField,
        stored: Option<&str>,
    ) -> Result<Option<ProviderCatalogCredentialProjection>, GatewayError> {
        let Some(stored) = stored else {
            return Ok(None);
        };
        if stored.is_empty() {
            return Err(provider_catalog_credential_error(
                "stored provider catalog credential is empty",
            ));
        }
        open_provider_catalog_credential(self, &key.provider_id, &key.id, field, stored)
            .map(Some)
            .map_err(provider_catalog_credential_error)
    }
}

fn provider_catalog_credential_error(message: &'static str) -> GatewayError {
    GatewayError::Internal(message.to_string())
}

#[cfg(test)]
mod tests;
