//! Apply the same validated configuration sections returned by preflight.
use super::super::{is_interactive_export_private_system_config_key, AdminAppState};
use super::config_document::ConfigImport;
use super::provider_config::{
    fixed_provider_import_endpoint_supported, imported_provider_ops_fallback_base_url,
    is_imported_redacted_secret, normalize_import_auth_config, normalize_import_endpoint_format,
    normalize_import_key_formats, normalize_optional_price, normalize_supported_capabilities,
    prepare_imported_provider_config, prepare_imported_secret_safe_body_rules,
    prepare_imported_secret_safe_header_rules, prepare_imported_secret_safe_json,
    prepare_imported_secret_safe_proxy, trim_required,
    validate_imported_provider_key_credential_state,
};
use super::provider_keys::{
    apply_imported_oauth_key_credentials, build_import_key_match_name,
    find_imported_provider_key_index, imported_key_auth_type, normalize_import_key_raw_payload,
    seed_imported_oauth_pool_score,
};
use super::provider_models::{
    build_import_provider_model_record, build_imported_oauth_provider_record,
    normalize_legacy_imported_oauth_provider,
};
use super::{
    invalid_request, normalize_imported_system_config_key, AggregateMutationJournal,
    SystemImportMode,
};
use crate::api::ai::admin_endpoint_signature_parts;
use crate::api::handlers::admin::model::ADMIN_EXTERNAL_MODELS_PROXY_NODE_CONFIG_KEY;
use crate::api::handlers::admin::provider::endpoints_admin::payloads::AdminProviderEndpointUpdatePatch;
use crate::api::handlers::admin::provider::shared::payloads::{
    AdminProviderCreateRequest, AdminProviderKeyCreateRequest, AdminProviderKeyUpdatePatch,
    AdminProviderUpdatePatch,
};
use crate::api::handlers::admin::provider::write::keys::build_provider_catalog_key_admin_cas_update;
use crate::api::handlers::admin::shared::normalize_json_object;
use crate::api::handlers::admin::system::shared::configs::{
    apply_admin_system_config_update, is_sensitive_admin_system_config_key,
};
use crate::api::handlers::public::normalize_admin_base_url;
use crate::api::handlers::shared::{
    ldap_attribute_description_is_valid, ldap_distinguished_name_is_valid,
    ldap_search_filter_is_valid, normalize_ldap_transport_server_url,
};
use crate::GatewayError;
use aether_admin::provider::endpoints as admin_provider_endpoints_pure;
use aether_admin::system::{
    parse_admin_system_config_nested_array, parse_admin_system_config_update, AdminImportMergeMode,
    AdminSystemConfigEndpoint as ImportedEndpoint, AdminSystemConfigEntry as ImportedSystemConfig,
    AdminSystemConfigImportStats, AdminSystemConfigProviderKey as ImportedProviderKey,
    AdminSystemConfigProviderModel as ImportedProviderModel,
};
use aether_data_contracts::repository::global_models::{
    CreateAdminGlobalModelRecord, UpdateAdminGlobalModelRecord,
};
use aether_data_runtime::repository::auth_modules::{
    CompareAndSwapLdapConfigResult, LdapBindPasswordUpdate, StoredLdapModuleConfig,
};
use aether_data_runtime::repository::oauth_providers::EncryptedSecretUpdate;
use axum::body::Bytes;
use axum::http;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

impl<'a> AdminAppState<'a> {
    pub(crate) async fn import_admin_system_config(
        &self,
        request_body: &Bytes,
    ) -> Result<Result<Value, (http::StatusCode, Value)>, GatewayError> {
        self.import_admin_system_config_with_mode(
            request_body,
            SystemImportMode::InteractiveUpload,
            None,
        )
        .await
    }

    pub(crate) async fn restore_admin_system_config_backup(
        &self,
        request_body: &Bytes,
        _authority: crate::infrastructure::backup::executor::BackupRestoreAuthority,
    ) -> Result<Result<Value, (http::StatusCode, Value)>, GatewayError> {
        self.import_admin_system_config_with_mode(
            request_body,
            SystemImportMode::RecoveryBackup,
            None,
        )
        .await
    }

    pub(super) async fn import_admin_system_config_with_mode(
        &self,
        request_body: &Bytes,
        mode: SystemImportMode,
        mut mutation_journal: Option<&mut AggregateMutationJournal>,
    ) -> Result<Result<Value, (http::StatusCode, Value)>, GatewayError> {
        if !self.has_global_model_data_reader()
            || !self.has_global_model_data_writer()
            || !self.has_provider_catalog_data_reader()
            || !self.has_provider_catalog_data_writer()
        {
            return Ok(Err((
                http::StatusCode::SERVICE_UNAVAILABLE,
                json!({ "detail": "Admin system data unavailable" }),
            )));
        }
        let ConfigImport {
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
        } = routed!(
            self.prevalidate_admin_system_config_import(request_body, mode)
                .await?
        );
        let mut stats = AdminSystemConfigImportStats::default();

        // Proxy nodes are deployment-local. Apply the model selector first,
        // mapping non-empty exported node references to direct mode.
        let mut existing_system_config_keys = self
            .list_system_config_entries()
            .await?
            .into_iter()
            .map(|entry| normalize_imported_system_config_key(&entry.key))
            .collect::<BTreeSet<_>>();
        for imported_config_item in imported_external_models_configs {
            let (_, system_config) = imported_config_item.into_parts();
            let exists =
                existing_system_config_keys.contains(ADMIN_EXTERNAL_MODELS_PROXY_NODE_CONFIG_KEY);
            match (exists, merge_mode) {
                (true, AdminImportMergeMode::Skip) => {
                    stats.system_configs.skipped += 1;
                    continue;
                }
                (true, AdminImportMergeMode::Error) => {
                    return Ok(Err(invalid_request(format!(
                        "SystemConfig '{ADMIN_EXTERNAL_MODELS_PROXY_NODE_CONFIG_KEY}' 已存在"
                    ))));
                }
                _ => {}
            }

            let imported_proxy_node_id = match system_config.value {
                Value::Null => None,
                Value::String(value) => {
                    let value = value.trim();
                    if value.is_empty() {
                        return Ok(Err(invalid_request(
                            "external_models_proxy_node_id 不能为空",
                        )));
                    }
                    Some(value.to_string())
                }
                _ => {
                    return Ok(Err(invalid_request(
                        "external_models_proxy_node_id 必须是字符串或 null",
                    )))
                }
            };
            // A portable import must not retain a deployment-local node reference. Rollback is
            // different: it runs on the same deployment and should restore the selector when
            // that node still exists, so a failed aggregate operation does not silently switch
            // the catalog to direct mode.
            let selector = if mode.is_rollback_checkpoint() {
                match imported_proxy_node_id.as_deref() {
                    Some(node_id) if self.find_proxy_node(node_id).await?.is_some() => {
                        Some(node_id)
                    }
                    _ => None,
                }
            } else {
                None
            };
            let request_bytes = Bytes::from(
                serde_json::to_vec(&json!({ "proxy_node_id": selector }))
                    .map_err(|err| GatewayError::Internal(err.to_string()))?,
            );
            match self
                .apply_admin_external_models_config_update(&request_bytes)
                .await?
            {
                Ok(_) => {
                    if exists {
                        stats.system_configs.updated += 1;
                    } else {
                        stats.system_configs.created += 1;
                        existing_system_config_keys
                            .insert(ADMIN_EXTERNAL_MODELS_PROXY_NODE_CONFIG_KEY.to_string());
                        if let Some(journal) = mutation_journal.as_deref_mut() {
                            journal
                                .system_config_keys
                                .insert(ADMIN_EXTERNAL_MODELS_PROXY_NODE_CONFIG_KEY.to_string());
                        }
                    }
                    if !mode.is_rollback_checkpoint() {
                        if let Some(node_id) = imported_proxy_node_id {
                            stats.errors.push(format!(
                            "外部模型目录代理节点 '{node_id}' 是当前部署的本地引用；代理节点未导入，已切换为直连"
                        ));
                        }
                    }
                }
                Err((status, payload)) => return Ok(Err((status, payload))),
            }
        }

        let mut global_models_by_name = self
            .list_all_admin_global_models_for_system_transfer()
            .await?
            .into_iter()
            .map(|model| (model.name.clone(), model))
            .collect::<BTreeMap<_, _>>();

        if !imported_proxy_nodes.is_empty() {
            let empty_proxy_node_ids = imported_proxy_nodes
                .iter()
                .filter(|node| {
                    node.value
                        .id
                        .as_deref()
                        .map(str::trim)
                        .is_none_or(|value| value.is_empty())
                })
                .count();
            stats.proxy_nodes.skipped = imported_proxy_nodes.len() as u64;
            if empty_proxy_node_ids > 0 {
                stats.errors.push(format!(
                    "检测到 {empty_proxy_node_ids} 个无效 proxy_nodes 项；当前 Rust 管理后端暂不支持导入代理节点"
                ));
            } else {
                stats.errors.push(
                    "当前 Rust 管理后端暂不支持导入代理节点；仅引用这些节点(node_id)的自动连接代理配置会被清除，手动 URL 代理配置会保留"
                        .to_string(),
                );
            }
        }
        let node_id_map = BTreeMap::<String, String>::new();

        for imported_model in imported_global_models {
            let (_, model) = imported_model.into_parts();
            let name = invalid!(trim_required(&model.name, "name"));
            let display_name = invalid!(trim_required(&model.display_name, "display_name"));
            let default_price_per_request = invalid!(normalize_optional_price(
                model.default_price_per_request,
                "default_price_per_request",
            ));
            let existing_model = global_models_by_name.get(&name);
            let default_tiered_pricing = invalid!(normalize_json_object(
                prepare_imported_secret_safe_json(
                    existing_model.and_then(|model| model.default_tiered_pricing.as_ref()),
                    model.default_tiered_pricing,
                    credentials_not_exported,
                ),
                "default_tiered_pricing",
            ));
            let supported_capabilities =
                normalize_supported_capabilities(model.supported_capabilities);
            let config = invalid!(normalize_json_object(
                prepare_imported_secret_safe_json(
                    existing_model.and_then(|model| model.config.as_ref()),
                    model.config,
                    credentials_not_exported,
                ),
                "config",
            ));

            if let Some(existing) = global_models_by_name.get(&name).cloned() {
                match merge_mode {
                    AdminImportMergeMode::Skip => {
                        stats.global_models.skipped += 1;
                    }
                    AdminImportMergeMode::Error => {
                        return Ok(Err(invalid_request(format!("GlobalModel '{name}' 已存在"))));
                    }
                    AdminImportMergeMode::Overwrite => {
                        let mut record = invalid!(UpdateAdminGlobalModelRecord::new(
                            existing.id.clone(),
                            display_name,
                            model.is_active,
                            default_price_per_request,
                            default_tiered_pricing,
                            supported_capabilities,
                            config,
                        )
                        .map_err(|err| err.to_string()));
                        record.usage_count = model.usage_count;
                        let Some(updated) = self.update_admin_global_model(&record).await? else {
                            return Ok(Err(invalid_request(format!(
                                "更新 GlobalModel '{name}' 失败"
                            ))));
                        };
                        global_models_by_name.insert(name, updated);
                        stats.global_models.updated += 1;
                    }
                }
                continue;
            }

            let mut record = invalid!(CreateAdminGlobalModelRecord::new(
                Uuid::new_v4().to_string(),
                name.clone(),
                display_name,
                model.is_active,
                default_price_per_request,
                default_tiered_pricing,
                supported_capabilities,
                config,
            )
            .map_err(|err| err.to_string()));
            record.usage_count = model.usage_count;
            let Some(created) = self.create_admin_global_model(&record).await? else {
                return Ok(Err(invalid_request(format!(
                    "创建 GlobalModel '{name}' 失败"
                ))));
            };
            let created_global_model_id = created.id.clone();
            global_models_by_name.insert(name, created);
            stats.global_models.created += 1;
            if let Some(journal) = mutation_journal.as_deref_mut() {
                journal.global_model_ids.insert(created_global_model_id);
            }
        }

        let mut providers_by_name = self
            .list_provider_catalog_providers(false)
            .await?
            .into_iter()
            .map(|provider| (provider.name.clone(), provider))
            .collect::<BTreeMap<_, _>>();

        for imported_provider_item in imported_providers {
            let (raw_provider, imported_provider) = imported_provider_item.into_parts();
            let provider_name = invalid!(trim_required(&imported_provider.name, "name"));
            invalid!(
                crate::provider_transport::validate_anthropic_compatibility_profile_config(
                    imported_provider.config.as_ref(),
                )
                .map_err(|_| "无效的 Anthropic compatibility profile".to_string())
            );
            let existing_provider = providers_by_name.get(&provider_name).cloned();

            let provider = if let Some(existing) = existing_provider {
                match merge_mode {
                    AdminImportMergeMode::Skip => {
                        stats.providers.skipped += 1;
                        existing
                    }
                    AdminImportMergeMode::Error => {
                        return Ok(Err(invalid_request(format!(
                            "Provider '{provider_name}' 已存在"
                        ))));
                    }
                    AdminImportMergeMode::Overwrite => {
                        let patch =
                            match AdminProviderUpdatePatch::from_object(raw_provider.clone()) {
                                Ok(patch) => patch,
                                Err(_) => {
                                    return Ok(Err(invalid_request(format!(
                                        "Provider '{provider_name}' 配置格式无效"
                                    ))));
                                }
                            };
                        let mut updated = invalid!(
                            self.build_admin_update_provider_record(&existing, patch)
                                .await
                        );
                        updated.proxy = prepare_imported_secret_safe_proxy(
                            existing.proxy.as_ref(),
                            imported_provider.proxy.clone(),
                            credentials_not_exported,
                            &node_id_map,
                        );
                        let provider_ops_fallback_base_url =
                            imported_provider_ops_fallback_base_url(&raw_provider);
                        updated.config = invalid!(prepare_imported_provider_config(
                            self,
                            &updated.id,
                            provider_ops_fallback_base_url.as_deref(),
                            existing.config.as_ref(),
                            imported_provider.config.clone(),
                            credentials_not_exported,
                        ));
                        let Some(persisted) =
                            self.update_provider_catalog_provider(&updated).await?
                        else {
                            return Ok(Err(invalid_request(format!(
                                "更新 Provider '{provider_name}' 失败"
                            ))));
                        };
                        providers_by_name.insert(provider_name.clone(), persisted.clone());
                        stats.providers.updated += 1;
                        persisted
                    }
                }
            } else {
                let payload = match serde_json::from_value::<AdminProviderCreateRequest>(
                    Value::Object(raw_provider.clone()),
                ) {
                    Ok(payload) => payload,
                    Err(_) => {
                        return Ok(Err(invalid_request(format!(
                            "Provider '{provider_name}' 配置格式无效"
                        ))));
                    }
                };
                let (mut record, shift_existing_priorities_from) =
                    invalid!(self.build_admin_create_provider_record(payload).await);
                if let Some(enable_format_conversion) = imported_provider.enable_format_conversion {
                    record.enable_format_conversion = enable_format_conversion;
                }
                record.proxy = prepare_imported_secret_safe_proxy(
                    None,
                    imported_provider.proxy.clone(),
                    credentials_not_exported,
                    &node_id_map,
                );
                let provider_ops_fallback_base_url =
                    imported_provider_ops_fallback_base_url(&raw_provider);
                record.config = invalid!(prepare_imported_provider_config(
                    self,
                    &record.id,
                    provider_ops_fallback_base_url.as_deref(),
                    None,
                    imported_provider.config.clone(),
                    credentials_not_exported,
                ));
                let Some(created) = self
                    .create_provider_catalog_provider(&record, shift_existing_priorities_from)
                    .await?
                else {
                    return Ok(Err(invalid_request(format!(
                        "创建 Provider '{provider_name}' 失败"
                    ))));
                };
                providers_by_name.insert(provider_name.clone(), created.clone());
                stats.providers.created += 1;
                if let Some(journal) = mutation_journal.as_deref_mut() {
                    journal.provider_ids.insert(created.id.clone());
                }
                created
            };

            let imported_endpoints = routed!(parse_admin_system_config_nested_array::<
                ImportedEndpoint,
            >(&raw_provider, "endpoints"));
            let mut existing_endpoints_by_format = self
                .list_provider_catalog_endpoints_by_provider_ids(std::slice::from_ref(&provider.id))
                .await?
                .into_iter()
                .map(|endpoint| (endpoint.api_format.clone(), endpoint))
                .collect::<BTreeMap<_, _>>();

            for imported_endpoint_item in imported_endpoints {
                let (raw_endpoint, imported_endpoint) = imported_endpoint_item.into_parts();
                let normalized_api_format = invalid!(normalize_import_endpoint_format(
                    &imported_endpoint.api_format
                ));
                invalid!(
                    crate::provider_transport::validate_anthropic_compatibility_profile_config(
                        imported_endpoint.config.as_ref(),
                    )
                    .map_err(|_| "无效的 Anthropic compatibility profile".to_string())
                );
                if !fixed_provider_import_endpoint_supported(
                    &provider.provider_type,
                    &normalized_api_format,
                ) {
                    let retired = existing_endpoints_by_format.remove(&normalized_api_format);
                    if let Some(mut retired) = retired {
                        if retired.is_active {
                            retired.is_active = false;
                            retired.updated_at_unix_secs = SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .ok()
                                .map(|duration| duration.as_secs());
                            let Some(_) = self.update_provider_catalog_endpoint(&retired).await?
                            else {
                                return Ok(Err(invalid_request(format!(
                                    "停用 Provider '{provider_name}' 的已移除 Endpoint '{normalized_api_format}' 失败"
                                ))));
                            };
                            stats.endpoints.updated += 1;
                        } else {
                            stats.endpoints.skipped += 1;
                        }
                    } else {
                        stats.endpoints.skipped += 1;
                    }
                    stats.errors.push(format!(
                        "固定 Provider '{provider_name}' 不再支持 Endpoint '{normalized_api_format}'，已跳过或停用"
                    ));
                    continue;
                }
                let existing_endpoint = existing_endpoints_by_format
                    .get(&normalized_api_format)
                    .cloned();

                if let Some(existing_endpoint) = existing_endpoint {
                    match merge_mode {
                        AdminImportMergeMode::Skip => {
                            stats.endpoints.skipped += 1;
                        }
                        AdminImportMergeMode::Error => {
                            return Ok(Err(invalid_request(format!(
                                "Endpoint '{normalized_api_format}' 已存在于 Provider '{provider_name}'"
                            ))));
                        }
                        AdminImportMergeMode::Overwrite => {
                            let Some((normalized_signature, api_family, endpoint_kind)) =
                                admin_endpoint_signature_parts(&normalized_api_format)
                            else {
                                return Ok(Err(invalid_request(format!(
                                    "无效的 api_format: {}",
                                    imported_endpoint.api_format
                                ))));
                            };
                            let patch = match AdminProviderEndpointUpdatePatch::from_object(
                                raw_endpoint.clone(),
                            ) {
                                Ok(patch) => patch,
                                Err(_) => {
                                    return Ok(Err(invalid_request(
                                        "Provider Endpoint 配置格式无效",
                                    )));
                                }
                            };
                            let (fields, payload) = patch.into_parts();
                            let normalized_base_url = match payload.base_url.as_deref() {
                                Some(base_url) => {
                                    Some(invalid!(normalize_admin_base_url(base_url)))
                                }
                                None => None,
                            };
                            let update_fields =
                                admin_provider_endpoints_pure::AdminProviderEndpointUpdateFields {
                                    base_url: normalized_base_url,
                                    custom_path: payload.custom_path,
                                    header_rules: prepare_imported_secret_safe_header_rules(
                                        existing_endpoint.header_rules.as_ref(),
                                        payload.header_rules,
                                        credentials_not_exported,
                                    ),
                                    body_rules: prepare_imported_secret_safe_body_rules(
                                        existing_endpoint.body_rules.as_ref(),
                                        payload.body_rules,
                                        credentials_not_exported,
                                    ),
                                    max_retries: payload.max_retries,
                                    is_active: payload.is_active,
                                    config: prepare_imported_secret_safe_json(
                                        existing_endpoint.config.as_ref(),
                                        payload.config,
                                        credentials_not_exported,
                                    ),
                                    proxy: payload.proxy,
                                    format_acceptance_config: prepare_imported_secret_safe_json(
                                        existing_endpoint.format_acceptance_config.as_ref(),
                                        payload.format_acceptance_config,
                                        credentials_not_exported,
                                    ),
                                };
                            let mut updated = invalid!(
                                admin_provider_endpoints_pure::apply_admin_provider_endpoint_update_fields(
                                    &existing_endpoint,
                                    |field| fields.contains(field),
                                    |field| fields.is_null(field),
                                    &update_fields,
                                )
                            );
                            if fields.contains("proxy") {
                                updated.proxy = prepare_imported_secret_safe_proxy(
                                    existing_endpoint.proxy.as_ref(),
                                    imported_endpoint.proxy.clone(),
                                    credentials_not_exported,
                                    &node_id_map,
                                );
                            }
                            updated.api_format = normalized_signature.to_string();
                            updated.api_family = Some(api_family.to_string());
                            updated.endpoint_kind = Some(endpoint_kind.to_string());
                            updated.updated_at_unix_secs = SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .ok()
                                .map(|duration| duration.as_secs());
                            let Some(persisted) =
                                self.update_provider_catalog_endpoint(&updated).await?
                            else {
                                return Ok(Err(invalid_request(format!(
                                    "更新 Endpoint '{normalized_api_format}' 失败"
                                ))));
                            };
                            existing_endpoints_by_format
                                .insert(normalized_api_format.clone(), persisted);
                            stats.endpoints.updated += 1;
                        }
                    }
                    continue;
                }

                let Some((normalized_signature, api_family, endpoint_kind)) =
                    admin_endpoint_signature_parts(&normalized_api_format)
                else {
                    return Ok(Err(invalid_request(format!(
                        "无效的 api_format: {}",
                        imported_endpoint.api_format
                    ))));
                };
                let now_unix_secs = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .map(|duration| duration.as_secs())
                    .unwrap_or(0);
                let mut record = invalid!(
                    admin_provider_endpoints_pure::build_admin_provider_endpoint_record(
                        Uuid::new_v4().to_string(),
                        provider.id.clone(),
                        normalized_signature.to_string(),
                        api_family.to_string(),
                        endpoint_kind.to_string(),
                        invalid!(normalize_admin_base_url(&imported_endpoint.base_url)),
                        imported_endpoint.custom_path.clone(),
                        prepare_imported_secret_safe_header_rules(
                            None,
                            imported_endpoint.header_rules.clone(),
                            credentials_not_exported,
                        ),
                        prepare_imported_secret_safe_body_rules(
                            None,
                            imported_endpoint.body_rules.clone(),
                            credentials_not_exported,
                        ),
                        imported_endpoint.max_retries.unwrap_or(2),
                        prepare_imported_secret_safe_json(
                            None,
                            imported_endpoint.config.clone(),
                            credentials_not_exported,
                        ),
                        prepare_imported_secret_safe_proxy(
                            None,
                            imported_endpoint.proxy.clone(),
                            credentials_not_exported,
                            &node_id_map,
                        ),
                        prepare_imported_secret_safe_json(
                            None,
                            imported_endpoint.format_acceptance_config.clone(),
                            credentials_not_exported,
                        ),
                        now_unix_secs,
                    )
                );
                record = record.with_health_score(1.0);
                record.is_active = imported_endpoint.is_active;
                let Some(created) = self.create_provider_catalog_endpoint(&record).await? else {
                    return Ok(Err(invalid_request(format!(
                        "创建 Endpoint '{normalized_api_format}' 失败"
                    ))));
                };
                let created_endpoint_id = created.id.clone();
                existing_endpoints_by_format.insert(normalized_api_format.clone(), created);
                stats.endpoints.created += 1;
                if let Some(journal) = mutation_journal.as_deref_mut() {
                    journal
                        .provider_endpoint_ids
                        .insert((provider.id.clone(), created_endpoint_id));
                }
            }

            let provider_endpoint_formats = existing_endpoints_by_format
                .keys()
                .cloned()
                .collect::<BTreeSet<_>>();
            let now_unix_secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|duration| duration.as_secs())
                .unwrap_or(0);

            let imported_keys = routed!(parse_admin_system_config_nested_array::<
                ImportedProviderKey,
            >(&raw_provider, "api_keys"));
            let mut existing_keys = self
                .list_provider_catalog_keys_by_provider_ids(std::slice::from_ref(&provider.id))
                .await?;

            for imported_key_item in imported_keys {
                let (raw_key, imported_key) = imported_key_item.into_parts();
                let (normalized_api_formats, missing_formats) =
                    normalize_import_key_formats(&imported_key, &provider_endpoint_formats);
                if !missing_formats.is_empty() {
                    stats.errors.push(format!(
                        "Key (Provider: {provider_name}) 的 api_formats 未配置对应 Endpoint，已跳过: {:?}",
                        missing_formats
                    ));
                }
                if normalized_api_formats.is_empty() {
                    stats.keys.skipped += 1;
                    continue;
                }

                let normalized_auth_config = invalid!(normalize_import_auth_config(
                    imported_key.auth_config.clone()
                ));
                let auth_type = imported_key_auth_type(&imported_key);
                let credentials_not_exported = invalid!(
                    validate_imported_provider_key_credential_state(&imported_key)
                );
                let normalized_raw_key = normalize_import_key_raw_payload(
                    &raw_key,
                    &auth_type,
                    &normalized_api_formats,
                    normalized_auth_config.clone(),
                    credentials_not_exported,
                );
                let existing_key_index = if credentials_not_exported {
                    build_import_key_match_name(&imported_key).and_then(|target_name| {
                        existing_keys.iter().position(|existing_key| {
                            existing_key
                                .auth_type
                                .trim()
                                .eq_ignore_ascii_case(&auth_type)
                                && existing_key.name == target_name
                        })
                    })
                } else {
                    invalid!(find_imported_provider_key_index(
                        self,
                        &imported_key,
                        &auth_type,
                        normalized_auth_config.as_ref(),
                        &existing_keys,
                    ))
                };

                if credentials_not_exported && existing_key_index.is_none() {
                    stats.keys.skipped += 1;
                    continue;
                }

                if let Some(existing_index) = existing_key_index {
                    let existing_key = existing_keys[existing_index].clone();
                    let previous_codex_credential_generation = existing_key
                        .upstream_metadata
                        .as_ref()
                        .and_then(Value::as_object)
                        .and_then(|metadata| metadata.get("codex"))
                        .and_then(|codex| {
                            aether_admin::provider::quota::codex_credential_generation(Some(codex))
                        })
                        .map(ToOwned::to_owned);
                    match merge_mode {
                        AdminImportMergeMode::Skip => {
                            stats.keys.skipped += 1;
                        }
                        AdminImportMergeMode::Error => {
                            return Ok(Err(invalid_request(format!(
                                "Provider '{provider_name}' 中存在重复 Key"
                            ))));
                        }
                        AdminImportMergeMode::Overwrite => {
                            let patch = match AdminProviderKeyUpdatePatch::from_object(
                                normalized_raw_key.clone(),
                            ) {
                                Ok(patch) => patch,
                                Err(_) => {
                                    return Ok(Err(invalid_request("Provider Key 配置格式无效")));
                                }
                            };
                            let mut updated = invalid!(
                                self.build_admin_update_provider_key_record(
                                    &provider,
                                    &existing_key,
                                    patch,
                                )
                                .await
                            );
                            if credentials_not_exported {
                                updated.encrypted_api_key = existing_key.encrypted_api_key.clone();
                                updated.encrypted_auth_config =
                                    existing_key.encrypted_auth_config.clone();
                            }
                            let oauth_credentials_supplied = if auth_type == "oauth" {
                                invalid!(apply_imported_oauth_key_credentials(
                                    self,
                                    &provider.provider_type,
                                    previous_codex_credential_generation.as_deref(),
                                    &raw_key,
                                    normalized_auth_config.as_ref(),
                                    &mut updated,
                                ))
                            } else {
                                false
                            };
                            updated.proxy = prepare_imported_secret_safe_proxy(
                                existing_key.proxy.as_ref(),
                                imported_key.proxy.clone(),
                                credentials_not_exported,
                                &node_id_map,
                            );
                            updated.fingerprint = invalid!(normalize_json_object(
                                prepare_imported_secret_safe_json(
                                    existing_key.fingerprint.as_ref(),
                                    imported_key.fingerprint.clone(),
                                    credentials_not_exported,
                                ),
                                "fingerprint",
                            ));
                            let admin_update = build_provider_catalog_key_admin_cas_update(
                                &existing_key,
                                updated.clone(),
                                &provider.provider_type,
                            );
                            if !self
                                .compare_and_update_provider_catalog_key_admin_state(&admin_update)
                                .await?
                            {
                                return Ok(Err((
                                    http::StatusCode::CONFLICT,
                                    json!({
                                        "detail": format!(
                                            "Provider '{provider_name}' 的 Key 已被其他请求更新，请重试"
                                        )
                                    }),
                                )));
                            }
                            let Some(mut persisted) = self
                                .read_provider_catalog_keys_by_ids(std::slice::from_ref(
                                    &updated.id,
                                ))
                                .await?
                                .into_iter()
                                .next()
                            else {
                                return Ok(Err(invalid_request(format!(
                                    "更新 Provider '{provider_name}' 的 Key 失败"
                                ))));
                            };
                            if updated.learned_rpm_limit != existing_key.learned_rpm_limit {
                                let Some(reloaded) = self
                                    .set_provider_catalog_key_learned_rpm_limit(
                                        &updated.id,
                                        updated.learned_rpm_limit,
                                        updated.updated_at_unix_secs,
                                    )
                                    .await?
                                else {
                                    return Ok(Err(invalid_request(format!(
                                        "更新 Provider '{provider_name}' 的 Key 失败"
                                    ))));
                                };
                                persisted = reloaded;
                            }
                            if oauth_credentials_supplied {
                                let Some(reloaded) = self
                                    .reset_provider_catalog_key_recovery_state_fenced(
                                        &updated.id,
                                        updated.encrypted_auth_config.as_deref().ok_or_else(|| {
                                            GatewayError::Internal(format!(
                                                "OAuth Provider '{provider_name}' imported without auth_config"
                                            ))
                                        })?,
                                    )
                                    .await?
                                else {
                                    return Ok(Err(invalid_request(format!(
                                        "更新 Provider '{provider_name}' 的 Key 失败"
                                    ))));
                                };
                                persisted = reloaded;
                                let _ = self
                                    .app()
                                    .invalidate_local_oauth_refresh_entry(&updated.id)
                                    .await;
                                seed_imported_oauth_pool_score(
                                    self,
                                    &provider.id,
                                    &persisted,
                                    now_unix_secs,
                                )
                                .await?;
                            }
                            existing_keys[existing_index] = persisted;
                            stats.keys.updated += 1;
                        }
                    }
                    continue;
                }

                let payload = match serde_json::from_value::<AdminProviderKeyCreateRequest>(
                    Value::Object(normalized_raw_key.clone()),
                ) {
                    Ok(payload) => payload,
                    Err(_) => return Ok(Err(invalid_request("Provider Key 配置格式无效"))),
                };
                let mut record = invalid!(
                    self.build_admin_create_provider_key_record(&provider, payload)
                        .await
                );
                let oauth_credentials_supplied = if auth_type == "oauth" {
                    invalid!(apply_imported_oauth_key_credentials(
                        self,
                        &provider.provider_type,
                        None,
                        &raw_key,
                        normalized_auth_config.as_ref(),
                        &mut record,
                    ))
                } else {
                    false
                };
                record.is_active = imported_key.is_active;
                record.global_priority_by_format = invalid!(normalize_json_object(
                    imported_key.global_priority_by_format.clone(),
                    "global_priority_by_format",
                ));
                record.proxy = prepare_imported_secret_safe_proxy(
                    None,
                    imported_key.proxy.clone(),
                    credentials_not_exported,
                    &node_id_map,
                );
                record.fingerprint = invalid!(normalize_json_object(
                    prepare_imported_secret_safe_json(
                        None,
                        imported_key.fingerprint.clone(),
                        credentials_not_exported,
                    ),
                    "fingerprint",
                ));
                let Some(created) = self.create_provider_catalog_key(&record).await? else {
                    return Ok(Err(invalid_request(format!(
                        "创建 Provider '{provider_name}' 的 Key 失败"
                    ))));
                };
                // Journal the row immediately after creation.  The pool-score seed below is a
                // separate write and may fail; recording first ensures aggregate compensation
                // can still remove this key when that follow-up operation aborts the import.
                if let Some(journal) = mutation_journal.as_deref_mut() {
                    journal
                        .provider_key_ids
                        .insert((provider.id.clone(), created.id.clone()));
                }
                if oauth_credentials_supplied {
                    seed_imported_oauth_pool_score(self, &provider.id, &created, now_unix_secs)
                        .await?;
                }
                existing_keys.push(created);
                stats.keys.created += 1;
            }

            let imported_models = routed!(parse_admin_system_config_nested_array::<
                ImportedProviderModel,
            >(&raw_provider, "models"));
            let mut existing_models_by_name = self
                .list_all_admin_provider_models_for_system_transfer(&provider.id)
                .await?
                .into_iter()
                .map(|model| (model.provider_model_name.clone(), model))
                .collect::<BTreeMap<_, _>>();

            for imported_model_item in imported_models {
                let (_, imported_model) = imported_model_item.into_parts();
                let Some(global_model_name) = imported_model
                    .global_model_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                else {
                    stats.errors.push(format!(
                        "跳过无 global_model_name 的模型 (Provider: {provider_name})"
                    ));
                    continue;
                };
                let Some(global_model_id) = global_models_by_name
                    .get(global_model_name)
                    .map(|model| model.id.clone())
                else {
                    stats.errors.push(format!(
                        "GlobalModel '{global_model_name}' 不存在，跳过模型"
                    ));
                    continue;
                };

                let provider_model_name = invalid!(trim_required(
                    &imported_model.provider_model_name,
                    "provider_model_name"
                ));
                let existing_model = existing_models_by_name.get(&provider_model_name).cloned();

                if let Some(existing_model) = existing_model {
                    match merge_mode {
                        AdminImportMergeMode::Skip => {
                            stats.models.skipped += 1;
                        }
                        AdminImportMergeMode::Error => {
                            return Ok(Err(invalid_request(format!(
                                "Model '{provider_model_name}' 已存在于 Provider '{provider_name}'"
                            ))));
                        }
                        AdminImportMergeMode::Overwrite => {
                            let record = invalid!(build_import_provider_model_record(
                                &provider.id,
                                Some(&existing_model.id),
                                Some(&existing_model),
                                &global_model_id,
                                &imported_model,
                                credentials_not_exported,
                            ));
                            let Some(updated) = self.update_admin_provider_model(&record).await?
                            else {
                                return Ok(Err(invalid_request(format!(
                                    "更新 Provider '{provider_name}' 的模型 '{provider_model_name}' 失败"
                                ))));
                            };
                            existing_models_by_name.insert(provider_model_name, updated);
                            stats.models.updated += 1;
                        }
                    }
                    continue;
                }

                let record = invalid!(build_import_provider_model_record(
                    &provider.id,
                    None,
                    None,
                    &global_model_id,
                    &imported_model,
                    credentials_not_exported,
                ));
                let Some(created) = self.create_admin_provider_model(&record).await? else {
                    return Ok(Err(invalid_request(format!(
                        "创建 Provider '{provider_name}' 的模型 '{provider_model_name}' 失败"
                    ))));
                };
                if let Some(journal) = mutation_journal.as_deref_mut() {
                    journal
                        .provider_model_ids
                        .insert((provider.id.clone(), created.id.clone()));
                }
                existing_models_by_name.insert(provider_model_name, created);
                stats.models.created += 1;
            }
        }

        if let Some(imported_ldap_item) = imported_ldap {
            let (_, ldap_config) = imported_ldap_item.into_parts();
            if !self.has_auth_module_writer() {
                stats.ldap.skipped += 1;
                stats
                    .errors
                    .push("当前运行环境不支持写入 LDAP 配置，已跳过 ldap_config".to_string());
            } else {
                let existing = self.get_ldap_module_config().await?;
                let server_url =
                    invalid!(trim_required(&ldap_config.server_url, "LDAP 服务器地址"));
                let server_url = invalid!(normalize_ldap_transport_server_url(
                    &server_url,
                    ldap_config.use_starttls,
                )
                .ok_or_else(|| {
                    "LDAP 服务器地址必须使用 ldaps://，或在启用 StartTLS 时使用 ldap://；不得包含凭据、查询参数或片段"
                        .to_string()
                }));
                let bind_dn = invalid!(trim_required(&ldap_config.bind_dn, "绑定 DN"));
                let base_dn = invalid!(trim_required(&ldap_config.base_dn, "Base DN"));
                if !ldap_distinguished_name_is_valid(&bind_dn)
                    || !ldap_distinguished_name_is_valid(&base_dn)
                {
                    return Ok(Err(invalid_request(
                        "LDAP 绑定 DN 或 Base DN 格式无效或过长",
                    )));
                }
                let user_search_filter = invalid!(trim_required(
                    ldap_config
                        .user_search_filter
                        .as_deref()
                        .unwrap_or("(uid={username})"),
                    "搜索过滤器",
                ));
                if !ldap_search_filter_is_valid(&user_search_filter) {
                    return Ok(Err(invalid_request(
                        "LDAP 搜索过滤器格式无效，必须包含 {username} 且使用有限的括号结构",
                    )));
                }
                let username_attr = invalid!(trim_required(
                    ldap_config.username_attr.as_deref().unwrap_or("uid"),
                    "用户名属性",
                ));
                let email_attr = invalid!(trim_required(
                    ldap_config.email_attr.as_deref().unwrap_or("mail"),
                    "邮箱属性",
                ));
                let display_name_attr = invalid!(trim_required(
                    ldap_config.display_name_attr.as_deref().unwrap_or("cn"),
                    "显示名称属性",
                ));
                if [
                    username_attr.as_str(),
                    email_attr.as_str(),
                    display_name_attr.as_str(),
                ]
                .into_iter()
                .any(|attribute| !ldap_attribute_description_is_valid(attribute))
                {
                    return Ok(Err(invalid_request(
                        "LDAP 用户名、邮箱或显示名称属性格式无效",
                    )));
                }
                let connect_timeout = ldap_config.connect_timeout.unwrap_or(10);
                if !(1..=60).contains(&connect_timeout) {
                    return Ok(Err(invalid_request(
                        "LDAP connect_timeout 必须在 1 到 60 秒之间",
                    )));
                }
                let config = StoredLdapModuleConfig {
                    server_url,
                    bind_dn,
                    // Password mutation is explicit and separate from the replacement snapshot.
                    // In particular, Preserve never copies a previously read ciphertext here.
                    bind_password_encrypted: None,
                    base_dn,
                    user_search_filter: Some(user_search_filter),
                    username_attr: Some(username_attr),
                    email_attr: Some(email_attr),
                    display_name_attr: Some(display_name_attr),
                    is_enabled: ldap_config.is_enabled,
                    is_exclusive: ldap_config.is_exclusive,
                    use_starttls: ldap_config.use_starttls,
                    connect_timeout: Some(connect_timeout),
                };
                let bind_password = ldap_config
                    .bind_password
                    .as_deref()
                    .map(str::trim)
                    .map(ToOwned::to_owned);
                if bind_password
                    .as_deref()
                    .is_some_and(is_imported_redacted_secret)
                {
                    return Ok(Err(invalid_request("LDAP 脱敏占位符不能作为绑定密码导入")));
                }
                let bind_password_update = match bind_password {
                    Some(password) if password.is_empty() => LdapBindPasswordUpdate::Clear,
                    Some(password) => LdapBindPasswordUpdate::Set(routed!(self
                        .encrypt_ldap_bind_password(&config, &password)
                        .ok_or_else(|| {
                            invalid_request("LDAP 绑定密码加密失败，请检查 Rust 数据加密配置")
                        }))),
                    None => LdapBindPasswordUpdate::Preserve,
                };
                if matches!(&bind_password_update, LdapBindPasswordUpdate::Preserve) {
                    if let Some(existing) = existing.as_ref() {
                        if existing
                            .bind_password_encrypted
                            .as_deref()
                            .is_some_and(|value| !value.trim().is_empty())
                        {
                            let binding_matches = invalid!(
                                crate::api::handlers::shared::ldap_bind_password_binding_matches(
                                    existing, &config,
                                )
                            );
                            if !binding_matches {
                                return Ok(Err(invalid_request(
                                    "导入 LDAP 时修改了服务器、StartTLS、bind DN 或 Base DN，必须提供绑定密码",
                                )));
                            }
                        }
                    }
                }
                let will_have_password = match &bind_password_update {
                    LdapBindPasswordUpdate::Set(ciphertext) => !ciphertext.trim().is_empty(),
                    LdapBindPasswordUpdate::Clear => false,
                    LdapBindPasswordUpdate::Preserve => existing
                        .as_ref()
                        .and_then(|config| config.bind_password_encrypted.as_deref())
                        .map(str::trim)
                        .is_some_and(|value| !value.is_empty()),
                };
                if existing.is_none()
                    && !matches!(&bind_password_update, LdapBindPasswordUpdate::Set(_))
                {
                    return Ok(Err(invalid_request("首次配置 LDAP 时必须设置绑定密码")));
                }
                if ldap_config.is_exclusive && !ldap_config.is_enabled {
                    return Ok(Err(invalid_request(
                        "仅允许 LDAP 登录 需要先启用 LDAP 认证",
                    )));
                }
                if ldap_config.is_enabled && !will_have_password {
                    return Ok(Err(invalid_request("启用 LDAP 认证 需要先设置绑定密码")));
                }
                if ldap_config.is_enabled && ldap_config.is_exclusive {
                    let admin_count = self
                        .count_active_local_admin_users_with_valid_password()
                        .await?;
                    if admin_count < 1 {
                        return Ok(Err(invalid_request(
                            "启用 LDAP 独占模式前，必须至少保留 1 个有效的本地管理员账户（含有效密码）作为紧急恢复通道",
                        )));
                    }
                }
                match (existing.is_some(), merge_mode) {
                    (true, AdminImportMergeMode::Skip) => stats.ldap.skipped += 1,
                    (true, AdminImportMergeMode::Error) => {
                        return Ok(Err(invalid_request("LDAP 配置已存在")));
                    }
                    (true, AdminImportMergeMode::Overwrite) => {
                        let Some(result) = self
                            .compare_and_swap_ldap_module_config(
                                existing.as_ref(),
                                &config,
                                &bind_password_update,
                            )
                            .await?
                        else {
                            return Ok(Err(invalid_request("更新 LDAP 配置失败")));
                        };
                        if result == CompareAndSwapLdapConfigResult::Conflict {
                            return Ok(Err((
                                http::StatusCode::CONFLICT,
                                json!({
                                    "detail": "LDAP 配置已被其他请求更新，请重试"
                                }),
                            )));
                        }
                        stats.ldap.updated += 1;
                    }
                    (false, _) => {
                        let Some(result) = self
                            .compare_and_swap_ldap_module_config(
                                None,
                                &config,
                                &bind_password_update,
                            )
                            .await?
                        else {
                            return Ok(Err(invalid_request("创建 LDAP 配置失败")));
                        };
                        let CompareAndSwapLdapConfigResult::Applied(created) = result else {
                            return Ok(Err((
                                http::StatusCode::CONFLICT,
                                json!({
                                    "detail": "LDAP 配置已被其他请求创建，请重试"
                                }),
                            )));
                        };
                        // Record the exact persisted snapshot before any later phase can fail.
                        // Compensation will delete it only if no concurrent write changed it.
                        if let Some(journal) = mutation_journal.as_deref_mut() {
                            journal.created_ldap_config = Some(created);
                        }
                        stats.ldap.created += 1;
                    }
                }
            }
        }

        if !imported_oauth_providers.is_empty() {
            let imported_oauth_provider_count = imported_oauth_providers.len();
            let mut oauth_by_type = self
                .list_oauth_provider_configs()
                .await?
                .into_iter()
                .map(|provider| (provider.provider_type.clone(), provider))
                .collect::<BTreeMap<_, _>>();

            for (index, imported_oauth_item) in imported_oauth_providers.into_iter().enumerate() {
                let (_, oauth_provider) = imported_oauth_item.into_parts();
                let original_provider_type = oauth_provider.provider_type.clone();
                let original_enabled = oauth_provider.is_enabled;
                let oauth_provider = invalid!(normalize_legacy_imported_oauth_provider(
                    oauth_provider,
                    &source_version,
                ));
                let provider_type = invalid!(trim_required(
                    &oauth_provider.provider_type,
                    "provider_type",
                ));
                let existed = oauth_by_type.contains_key(&provider_type);
                if existed {
                    match merge_mode {
                        AdminImportMergeMode::Skip => {
                            stats.oauth.skipped += 1;
                            continue;
                        }
                        AdminImportMergeMode::Error => {
                            return Ok(Err(invalid_request(format!(
                                "OAuth Provider '{provider_type}' 已存在"
                            ))));
                        }
                        AdminImportMergeMode::Overwrite => {}
                    }
                }

                let display_name =
                    invalid!(trim_required(&oauth_provider.display_name, "display_name"));
                let client_id = invalid!(trim_required(&oauth_provider.client_id, "client_id"));
                let redirect_uri =
                    invalid!(trim_required(&oauth_provider.redirect_uri, "redirect_uri"));
                let frontend_callback_url = invalid!(trim_required(
                    &oauth_provider.frontend_callback_url,
                    "frontend_callback_url",
                ));
                let mut record = invalid!(build_imported_oauth_provider_record(
                    &oauth_provider,
                    EncryptedSecretUpdate::Preserve,
                ));
                record.provider_type = provider_type.clone();
                record.display_name = display_name;
                record.client_id = client_id;
                record.redirect_uri = redirect_uri;
                record.frontend_callback_url = frontend_callback_url;

                // Bind imported plaintext to the final normalized record, including all
                // endpoint and redirect fields.  Never seal using provider_type alone.
                record.client_secret_encrypted =
                    match oauth_provider.client_secret.as_deref().map(str::trim) {
                        Some(secret) if is_imported_redacted_secret(secret) => {
                            EncryptedSecretUpdate::Preserve
                        }
                        Some(secret) if !secret.is_empty() => EncryptedSecretUpdate::Set(routed!(
                        crate::api::handlers::shared::seal_identity_oauth_provider_client_secret(
                            self.as_ref(),
                            &record,
                            secret,
                        )
                        .map_err(|message| invalid_request(message))
                    )),
                        _ => EncryptedSecretUpdate::Preserve,
                    };

                // A redacted/omitted secret may preserve an existing value only when the
                // complete OAuth binding is unchanged.  Otherwise the old secret would be
                // replayed against a different client or endpoint after an overwrite import.
                if matches!(
                    &record.client_secret_encrypted,
                    EncryptedSecretUpdate::Preserve
                ) {
                    if let Some(existing) = oauth_by_type.get(&provider_type) {
                        if existing
                            .client_secret_encrypted
                            .as_deref()
                            .is_some_and(|value| !value.trim().is_empty())
                        {
                            let binding_matches = invalid!(
                                crate::api::handlers::shared::identity_oauth_provider_secret_binding_matches(
                                    existing,
                                    &record,
                                )
                            );
                            if !binding_matches {
                                return Ok(Err(invalid_request(
                                    "导入 OAuth Provider 时修改了 Client ID、端点或 redirect_uri，必须提供 client_secret",
                                )));
                            }
                        }
                    }
                }

                let Some(persisted) = self.upsert_oauth_provider_config(&record).await? else {
                    stats.oauth.skipped += (imported_oauth_provider_count - index) as u64;
                    stats.errors.push(
                        "当前运行环境不支持 OAuth Provider 配置读写，已跳过 oauth_providers"
                            .to_string(),
                    );
                    break;
                };
                oauth_by_type.insert(provider_type.clone(), persisted);
                if original_enabled && !oauth_provider.is_enabled {
                    stats.errors.push(format!(
                        "旧版 OAuth Provider '{original_provider_type}' 已安全迁移并停用，请复核域名白名单后重新启用"
                    ));
                }
                if existed {
                    stats.oauth.updated += 1;
                } else {
                    stats.oauth.created += 1;
                    if let Some(journal) = mutation_journal.as_deref_mut() {
                        journal.oauth_provider_types.insert(provider_type.clone());
                    }
                }
            }
        }

        let mut referral_settings = serde_json::Map::new();
        let mut referral_config_changes = Vec::new();
        for imported_config_item in imported_system_configs {
            let (_, system_config) = imported_config_item.into_parts();
            let ImportedSystemConfig {
                key,
                value,
                description,
            } = system_config;
            let normalized_key = normalize_imported_system_config_key(&key);
            if credentials_not_exported
                && (is_sensitive_admin_system_config_key(&normalized_key)
                    || is_interactive_export_private_system_config_key(&normalized_key))
            {
                stats.system_configs.skipped += 1;
                continue;
            }
            let exists = existing_system_config_keys.contains(&normalized_key);
            match (exists, merge_mode) {
                (true, AdminImportMergeMode::Skip) => {
                    stats.system_configs.skipped += 1;
                    continue;
                }
                (true, AdminImportMergeMode::Error) => {
                    return Ok(Err(invalid_request(format!(
                        "SystemConfig '{normalized_key}' 已存在"
                    ))));
                }
                _ => {}
            }

            let request_bytes = Bytes::from(
                serde_json::to_vec(&json!({
                    "value": value,
                    "description": description,
                }))
                .map_err(|err| GatewayError::Internal(err.to_string()))?,
            );
            if crate::AppState::is_referral_settings_key(&normalized_key) {
                let update = routed!(parse_admin_system_config_update(&key, &request_bytes));
                referral_settings.insert(update.normalized_key, update.value);
                referral_config_changes.push((normalized_key.clone(), exists));
                existing_system_config_keys.insert(normalized_key);
                continue;
            }
            let update_result =
                apply_admin_system_config_update(self, &key, &request_bytes).await?;
            match update_result {
                Ok(_) => {
                    if exists {
                        stats.system_configs.updated += 1;
                    } else {
                        stats.system_configs.created += 1;
                        existing_system_config_keys.insert(normalized_key.clone());
                        if let Some(journal) = mutation_journal.as_deref_mut() {
                            journal.system_config_keys.insert(normalized_key);
                        }
                    }
                }
                Err((status, payload)) => return Ok(Err((status, payload))),
            }
        }

        // A valid imported rule group must not depend on JSON field ordering.
        // The same transaction and dependency check also apply during checkpoint restoration.
        if !referral_settings.is_empty() {
            self.app()
                .update_referral_settings(referral_settings)
                .await?;
            for (key, exists) in referral_config_changes {
                if exists {
                    stats.system_configs.updated += 1;
                } else {
                    stats.system_configs.created += 1;
                    if let Some(journal) = mutation_journal.as_deref_mut() {
                        journal.system_config_keys.insert(key);
                    }
                }
            }
        }

        Ok(Ok(json!({
            "message": "配置导入成功",
            "stats": stats,
        })))
    }
}
