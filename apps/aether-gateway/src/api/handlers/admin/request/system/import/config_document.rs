//! Typed config sections and their deterministic application order.
use super::provider_config::imported_config_credentials_not_exported;
use super::{invalid_request, normalize_imported_system_config_key, SystemImportMode};
use crate::api::handlers::admin::model::ADMIN_EXTERNAL_MODELS_PROXY_NODE_CONFIG_KEY;
use aether_admin::system::{
    parse_admin_system_config_array, parse_admin_system_config_import_request,
    parse_admin_system_config_optional_object, AdminImportMergeMode,
    AdminSystemConfigEntry as ImportedSystemConfig,
    AdminSystemConfigGlobalModel as ImportedGlobalModel,
    AdminSystemConfigLdap as ImportedLdapConfig,
    AdminSystemConfigOAuthProvider as ImportedOAuthProvider,
    AdminSystemConfigProvider as ImportedProvider, AdminSystemConfigProxyNode as ImportedProxyNode,
    ParsedAdminSystemConfigObject as Item,
};
use axum::http;
use serde_json::Value;

/// The validated sections retain raw field presence for patch semantics.
/// Keeping the original request bytes is unnecessary once decoding succeeds.
pub(super) struct ConfigImport {
    pub(super) source_version: String,
    pub(super) credentials_not_exported: bool,
    pub(super) merge_mode: AdminImportMergeMode,
    pub(super) imported_global_models: Vec<Item<ImportedGlobalModel>>,
    pub(super) imported_providers: Vec<Item<ImportedProvider>>,
    pub(super) imported_proxy_nodes: Vec<Item<ImportedProxyNode>>,
    pub(super) imported_ldap: Option<Item<ImportedLdapConfig>>,
    pub(super) imported_oauth_providers: Vec<Item<ImportedOAuthProvider>>,
    pub(super) imported_external_models_configs: Vec<Item<ImportedSystemConfig>>,
    pub(super) imported_system_configs: Vec<Item<ImportedSystemConfig>>,
}

impl ConfigImport {
    pub(super) fn parse(
        request_body: &[u8],
        mode: SystemImportMode,
    ) -> Result<Self, (http::StatusCode, Value)> {
        let parsed = parse_admin_system_config_import_request(request_body)?;
        let source_version = parsed.request.document.version;
        let root = parsed.root;
        let credentials_not_exported =
            imported_config_credentials_not_exported(&root).map_err(invalid_request)?;
        let merge_mode = parsed.request.merge_mode;
        let imported_global_models = parse_admin_system_config_array(&root, "global_models")?;
        let imported_providers = parse_admin_system_config_array(&root, "providers")?;
        let imported_proxy_nodes = parse_admin_system_config_array(&root, "proxy_nodes")?;
        if mode.restores_credentials() && !imported_proxy_nodes.is_empty() {
            return Err(invalid_request(
                "恢复备份包含 proxy_nodes，但当前恢复入口不支持安全恢复代理节点",
            ));
        }
        let imported_ldap = parse_admin_system_config_optional_object(&root, "ldap_config")?;
        let imported_oauth_providers = parse_admin_system_config_array(&root, "oauth_providers")?;
        let imported_system_configs =
            parse_admin_system_config_array::<ImportedSystemConfig>(&root, "system_configs")?;

        // Resolve the deployment-local model selector before applying the rest of the document.
        let (imported_external_models_configs, mut imported_system_configs): (Vec<_>, Vec<_>) =
            imported_system_configs.into_iter().partition(|item| {
                normalize_imported_system_config_key(&item.value.key)
                    == ADMIN_EXTERNAL_MODELS_PROXY_NODE_CONFIG_KEY
            });
        // Destination-bound secrets must be applied after their destination fields.  Recovery
        // documents are user-controlled JSON and do not guarantee any ordering.
        imported_system_configs.sort_by_key(|item| {
            matches!(
                normalize_imported_system_config_key(&item.value.key).as_str(),
                "smtp_password" | "module.bark_push.device_key"
            )
        });
        Ok(Self {
            source_version,
            credentials_not_exported,
            merge_mode,
            imported_global_models,
            imported_providers,
            imported_proxy_nodes,
            imported_ldap,
            imported_oauth_providers,
            imported_external_models_configs,
            imported_system_configs,
        })
    }
}
