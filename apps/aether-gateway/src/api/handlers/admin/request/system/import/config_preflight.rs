//! Read-only semantic checks against the destination before any configuration write.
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
    find_imported_provider_key_index, imported_key_auth_type,
    imported_provider_credential_identity, normalize_import_key_raw_payload,
    prevalidate_imported_provider_key_uniqueness,
};
use super::provider_models::{
    build_import_provider_model_record, build_imported_oauth_provider_record,
    normalize_legacy_imported_oauth_provider,
};
use super::{invalid_request, normalize_imported_system_config_key, SystemImportMode};
use crate::api::ai::admin_endpoint_signature_parts;
use crate::api::handlers::admin::model::ADMIN_EXTERNAL_MODELS_PROXY_NODE_CONFIG_KEY;
use crate::api::handlers::admin::provider::endpoints_admin::payloads::AdminProviderEndpointUpdatePatch;
use crate::api::handlers::admin::provider::shared::payloads::{
    AdminProviderCreateRequest, AdminProviderKeyCreateRequest, AdminProviderKeyUpdatePatch,
    AdminProviderUpdatePatch,
};
use crate::api::handlers::admin::provider::write::keys::build_admin_update_provider_key_record_with_existing_keys;
use crate::api::handlers::admin::shared::normalize_json_object;
use crate::api::handlers::admin::system::shared::configs::is_sensitive_admin_system_config_key;
use crate::api::handlers::public::normalize_admin_base_url;
use crate::api::handlers::shared::{
    ldap_attribute_description_is_valid, ldap_distinguished_name_is_valid,
    ldap_search_filter_is_valid, normalize_ldap_transport_server_url,
};
use crate::GatewayError;
use aether_admin::provider::endpoints as admin_provider_endpoints_pure;
use aether_admin::system::{
    parse_admin_system_config_nested_array, parse_admin_system_config_update, AdminImportMergeMode,
    AdminSystemConfigEndpoint as ImportedEndpoint,
    AdminSystemConfigProviderKey as ImportedProviderKey,
    AdminSystemConfigProviderModel as ImportedProviderModel,
};
use aether_data_contracts::repository::global_models::{
    CreateAdminGlobalModelRecord, UpdateAdminGlobalModelRecord,
};
use aether_data_runtime::repository::auth_modules::{
    LdapBindPasswordUpdate, StoredLdapModuleConfig,
};
use aether_data_runtime::repository::oauth_providers::EncryptedSecretUpdate;
use axum::http;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

impl<'a> AdminAppState<'a> {
    pub(super) async fn prevalidate_admin_system_config_import(
        &self,
        request_body: &[u8],
        mode: SystemImportMode,
    ) -> Result<Result<ConfigImport, (http::StatusCode, Value)>, GatewayError> {
        let document = routed!(ConfigImport::parse(request_body, mode));
        let ConfigImport {
            source_version,
            credentials_not_exported,
            merge_mode,
            imported_global_models,
            imported_providers,
            imported_proxy_nodes: _,
            imported_ldap,
            imported_oauth_providers,
            imported_external_models_configs,
            imported_system_configs,
        } = &document;
        let (credentials_not_exported, merge_mode) = (*credentials_not_exported, *merge_mode);
        let mut existing_system_config_keys = self
            .list_system_config_entries()
            .await?
            .into_iter()
            .map(|entry| normalize_imported_system_config_key(&entry.key))
            .collect::<BTreeSet<_>>();
        for imported_config_item in imported_external_models_configs {
            let config = &imported_config_item.value;
            let exists =
                existing_system_config_keys.contains(ADMIN_EXTERNAL_MODELS_PROXY_NODE_CONFIG_KEY);
            match (exists, merge_mode) {
                (true, AdminImportMergeMode::Skip) => continue,
                (true, AdminImportMergeMode::Error) => {
                    return Ok(Err(invalid_request(format!(
                        "SystemConfig '{ADMIN_EXTERNAL_MODELS_PROXY_NODE_CONFIG_KEY}' 已存在"
                    ))));
                }
                _ => {}
            }
            match &config.value {
                Value::Null => {}
                Value::String(value) if !value.trim().is_empty() => {}
                Value::String(_) => {
                    return Ok(Err(invalid_request(
                        "external_models_proxy_node_id 不能为空",
                    )));
                }
                _ => {
                    return Ok(Err(invalid_request(
                        "external_models_proxy_node_id 必须是字符串或 null",
                    )));
                }
            }
            existing_system_config_keys
                .insert(ADMIN_EXTERNAL_MODELS_PROXY_NODE_CONFIG_KEY.to_string());
        }

        let mut global_models_by_name = self
            .list_all_admin_global_models_for_system_transfer()
            .await?
            .into_iter()
            .map(|model| (model.name.clone(), (model.id.clone(), Some(model))))
            .collect::<BTreeMap<_, _>>();
        for imported_model_item in imported_global_models {
            let model = &imported_model_item.value;
            let name = invalid!(trim_required(&model.name, "name"));
            let display_name = invalid!(trim_required(&model.display_name, "display_name"));
            let default_price_per_request = invalid!(normalize_optional_price(
                model.default_price_per_request,
                "default_price_per_request",
            ));
            let existing_model = global_models_by_name
                .get(&name)
                .and_then(|(_, model)| model.as_ref());
            let default_tiered_pricing = invalid!(normalize_json_object(
                prepare_imported_secret_safe_json(
                    existing_model.and_then(|model| model.default_tiered_pricing.as_ref()),
                    model.default_tiered_pricing.clone(),
                    credentials_not_exported,
                ),
                "default_tiered_pricing",
            ));
            let supported_capabilities =
                normalize_supported_capabilities(model.supported_capabilities.clone());
            let config = invalid!(normalize_json_object(
                prepare_imported_secret_safe_json(
                    existing_model.and_then(|model| model.config.as_ref()),
                    model.config.clone(),
                    credentials_not_exported,
                ),
                "config",
            ));
            if let Some((existing_id, _)) = global_models_by_name.get(&name).cloned() {
                match merge_mode {
                    AdminImportMergeMode::Skip => continue,
                    AdminImportMergeMode::Error => {
                        return Ok(Err(invalid_request(format!("GlobalModel '{name}' 已存在"))));
                    }
                    AdminImportMergeMode::Overwrite => {
                        invalid!(UpdateAdminGlobalModelRecord::new(
                            existing_id,
                            display_name,
                            model.is_active,
                            default_price_per_request,
                            default_tiered_pricing,
                            supported_capabilities,
                            config,
                        )
                        .map_err(|err| err.to_string()));
                    }
                }
            } else {
                let id = Uuid::new_v4().to_string();
                invalid!(CreateAdminGlobalModelRecord::new(
                    id.clone(),
                    name.clone(),
                    display_name,
                    model.is_active,
                    default_price_per_request,
                    default_tiered_pricing,
                    supported_capabilities,
                    config,
                )
                .map_err(|err| err.to_string()));
                global_models_by_name.insert(name, (id, None));
            }
        }

        let mut providers_by_name = self
            .list_provider_catalog_providers(false)
            .await?
            .into_iter()
            .map(|provider| (provider.name.clone(), provider))
            .collect::<BTreeMap<_, _>>();
        let mut endpoints_by_provider = BTreeMap::<
            String,
            BTreeMap<
                String,
                aether_data_contracts::repository::provider_catalog::StoredProviderCatalogEndpoint,
            >,
        >::new();
        let mut keys_by_provider = BTreeMap::<
            String,
            Vec<aether_data_contracts::repository::provider_catalog::StoredProviderCatalogKey>,
        >::new();
        let mut models_by_provider = BTreeMap::<
            String,
            BTreeMap<
                String,
                (
                    String,
                    Option<
                        aether_data_contracts::repository::global_models::StoredAdminProviderModel,
                    >,
                ),
            >,
        >::new();
        let node_id_map = BTreeMap::<String, String>::new();

        for imported_provider_item in imported_providers {
            let raw_provider = &imported_provider_item.raw;
            let imported_provider = &imported_provider_item.value;
            let provider_name = invalid!(trim_required(&imported_provider.name, "name"));
            invalid!(
                crate::provider_transport::validate_anthropic_compatibility_profile_config(
                    imported_provider.config.as_ref(),
                )
                .map_err(|_| "无效的 Anthropic compatibility profile".to_string())
            );

            let existing_provider = providers_by_name.get(&provider_name).cloned();
            if existing_provider.is_some() && merge_mode == AdminImportMergeMode::Error {
                return Ok(Err(invalid_request(format!(
                    "Provider '{provider_name}' 已存在"
                ))));
            }
            let provider = if let Some(existing) = existing_provider {
                if merge_mode == AdminImportMergeMode::Skip {
                    existing
                } else {
                    let patch = AdminProviderUpdatePatch::from_object(raw_provider.clone())
                        .map_err(|_| "Provider 配置格式无效".to_string());
                    let patch = invalid!(patch);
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
                        imported_provider_ops_fallback_base_url(raw_provider);
                    updated.config = invalid!(prepare_imported_provider_config(
                        self,
                        &updated.id,
                        provider_ops_fallback_base_url.as_deref(),
                        existing.config.as_ref(),
                        imported_provider.config.clone(),
                        credentials_not_exported,
                    ));
                    updated
                }
            } else {
                let payload = serde_json::from_value::<AdminProviderCreateRequest>(Value::Object(
                    raw_provider.clone(),
                ))
                .map_err(|_| format!("Provider '{provider_name}' 配置格式无效"));
                let payload = invalid!(payload);
                let (mut record, _) =
                    invalid!(self.build_admin_create_provider_record(payload).await);
                record.name = provider_name.clone();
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
                    imported_provider_ops_fallback_base_url(raw_provider);
                record.config = invalid!(prepare_imported_provider_config(
                    self,
                    &record.id,
                    provider_ops_fallback_base_url.as_deref(),
                    None,
                    imported_provider.config.clone(),
                    credentials_not_exported,
                ));
                record
            };

            let mut existing_endpoints_by_format =
                match endpoints_by_provider.remove(&provider_name) {
                    Some(endpoints) => endpoints,
                    None => self
                        .list_provider_catalog_endpoints_by_provider_ids(std::slice::from_ref(
                            &provider.id,
                        ))
                        .await?
                        .into_iter()
                        .map(|endpoint| (endpoint.api_format.clone(), endpoint))
                        .collect(),
                };
            let imported_endpoints = routed!(parse_admin_system_config_nested_array::<
                ImportedEndpoint,
            >(raw_provider, "endpoints"));
            for imported_endpoint_item in imported_endpoints {
                let (raw_endpoint, imported_endpoint) = imported_endpoint_item.into_parts();
                let normalized_api_format = invalid!(normalize_import_endpoint_format(
                    &imported_endpoint.api_format,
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
                    existing_endpoints_by_format.remove(&normalized_api_format);
                    continue;
                }
                let existing_endpoint = existing_endpoints_by_format
                    .get(&normalized_api_format)
                    .cloned();
                if existing_endpoint.is_some() {
                    if merge_mode == AdminImportMergeMode::Error {
                        return Ok(Err(invalid_request(format!(
                            "Endpoint '{normalized_api_format}' 已存在于 Provider '{provider_name}'"
                        ))));
                    }
                    if merge_mode == AdminImportMergeMode::Skip {
                        continue;
                    }
                }
                let Some((signature, api_family, endpoint_kind)) =
                    admin_endpoint_signature_parts(&normalized_api_format)
                else {
                    return Ok(Err(invalid_request(format!(
                        "无效的 api_format: {}",
                        imported_endpoint.api_format
                    ))));
                };
                let endpoint = if let Some(existing) = existing_endpoint.as_ref() {
                    let patch = AdminProviderEndpointUpdatePatch::from_object(raw_endpoint)
                        .map_err(|_| "Provider Endpoint 配置格式无效".to_string());
                    let patch = invalid!(patch);
                    let (fields, payload) = patch.into_parts();
                    let normalized_base_url = payload
                        .base_url
                        .as_deref()
                        .map(normalize_admin_base_url)
                        .transpose();
                    let normalized_base_url = invalid!(normalized_base_url);
                    let update_fields =
                        admin_provider_endpoints_pure::AdminProviderEndpointUpdateFields {
                            base_url: normalized_base_url,
                            custom_path: payload.custom_path,
                            header_rules: prepare_imported_secret_safe_header_rules(
                                existing.header_rules.as_ref(),
                                payload.header_rules,
                                credentials_not_exported,
                            ),
                            body_rules: prepare_imported_secret_safe_body_rules(
                                existing.body_rules.as_ref(),
                                payload.body_rules,
                                credentials_not_exported,
                            ),
                            max_retries: payload.max_retries,
                            is_active: payload.is_active,
                            config: prepare_imported_secret_safe_json(
                                existing.config.as_ref(),
                                payload.config,
                                credentials_not_exported,
                            ),
                            proxy: payload.proxy,
                            format_acceptance_config: prepare_imported_secret_safe_json(
                                existing.format_acceptance_config.as_ref(),
                                payload.format_acceptance_config,
                                credentials_not_exported,
                            ),
                        };
                    let mut updated = invalid!(
                        admin_provider_endpoints_pure::apply_admin_provider_endpoint_update_fields(
                            existing,
                            |field| fields.contains(field),
                            |field| fields.is_null(field),
                            &update_fields,
                        )
                    );
                    updated.api_format = signature.to_string();
                    updated.api_family = Some(api_family.to_string());
                    updated.endpoint_kind = Some(endpoint_kind.to_string());
                    updated
                } else {
                    invalid!(
                        admin_provider_endpoints_pure::build_admin_provider_endpoint_record(
                            Uuid::new_v4().to_string(),
                            provider.id.clone(),
                            signature.to_string(),
                            api_family.to_string(),
                            endpoint_kind.to_string(),
                            imported_endpoint.is_active,
                            invalid!(normalize_admin_base_url(&imported_endpoint.base_url)),
                            imported_endpoint.custom_path,
                            prepare_imported_secret_safe_header_rules(
                                None,
                                imported_endpoint.header_rules,
                                credentials_not_exported,
                            ),
                            prepare_imported_secret_safe_body_rules(
                                None,
                                imported_endpoint.body_rules,
                                credentials_not_exported,
                            ),
                            imported_endpoint.max_retries.unwrap_or(2),
                            prepare_imported_secret_safe_json(
                                None,
                                imported_endpoint.config,
                                credentials_not_exported,
                            ),
                            prepare_imported_secret_safe_proxy(
                                None,
                                imported_endpoint.proxy,
                                credentials_not_exported,
                                &node_id_map,
                            ),
                            prepare_imported_secret_safe_json(
                                None,
                                imported_endpoint.format_acceptance_config,
                                credentials_not_exported,
                            ),
                            0,
                        )
                    )
                };
                existing_endpoints_by_format.insert(normalized_api_format, endpoint);
            }

            let endpoint_formats = existing_endpoints_by_format
                .keys()
                .cloned()
                .collect::<BTreeSet<_>>();
            let mut existing_keys = match keys_by_provider.remove(&provider_name) {
                Some(keys) => keys,
                None => {
                    self.list_provider_catalog_keys_by_provider_ids(std::slice::from_ref(
                        &provider.id,
                    ))
                    .await?
                }
            };
            let imported_keys = routed!(parse_admin_system_config_nested_array::<
                ImportedProviderKey,
            >(raw_provider, "api_keys"));
            let mut imported_credential_identities = BTreeSet::new();
            for imported_key_item in imported_keys {
                let (raw_key, imported_key) = imported_key_item.into_parts();
                let (normalized_api_formats, _) =
                    normalize_import_key_formats(&imported_key, &endpoint_formats);
                if normalized_api_formats.is_empty() {
                    continue;
                }
                let normalized_auth_config = invalid!(normalize_import_auth_config(
                    imported_key.auth_config.clone()
                ));
                let auth_type = imported_key_auth_type(&imported_key);
                let credentials_not_exported = invalid!(
                    validate_imported_provider_key_credential_state(&imported_key)
                );
                if imported_provider_credential_identity(
                    &imported_key,
                    &auth_type,
                    normalized_auth_config.as_ref(),
                )
                .is_some_and(|identity| !imported_credential_identities.insert(identity))
                {
                    return Ok(Err(invalid_request(format!(
                        "Provider '{provider_name}' 的凭据在导入文档中重复"
                    ))));
                }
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
                    continue;
                }
                if existing_key_index.is_some() && merge_mode == AdminImportMergeMode::Skip {
                    continue;
                }
                let mut record = if let Some(existing_index) = existing_key_index {
                    if merge_mode == AdminImportMergeMode::Error {
                        return Ok(Err(invalid_request(format!(
                            "Provider '{provider_name}' 中存在重复 Key"
                        ))));
                    }
                    let patch = AdminProviderKeyUpdatePatch::from_object(normalized_raw_key)
                        .map_err(|_| "Provider Key 配置格式无效".to_string());
                    let patch = invalid!(patch);
                    let mut record =
                        invalid!(build_admin_update_provider_key_record_with_existing_keys(
                            self,
                            &provider,
                            &existing_keys[existing_index],
                            &existing_keys,
                            patch,
                        ));
                    if credentials_not_exported {
                        record.encrypted_api_key =
                            existing_keys[existing_index].encrypted_api_key.clone();
                        record.encrypted_auth_config =
                            existing_keys[existing_index].encrypted_auth_config.clone();
                    }
                    record
                } else {
                    invalid!(prevalidate_imported_provider_key_uniqueness(
                        self,
                        &imported_key,
                        &auth_type,
                        normalized_auth_config.as_ref(),
                        &existing_keys,
                    ));
                    let payload = serde_json::from_value::<AdminProviderKeyCreateRequest>(
                        Value::Object(normalized_raw_key),
                    )
                    .map_err(|_| "Provider Key 配置格式无效".to_string());
                    invalid!(
                        self.build_admin_create_provider_key_record(&provider, invalid!(payload))
                            .await
                    )
                };
                if auth_type == "oauth" {
                    invalid!(apply_imported_oauth_key_credentials(
                        self,
                        &provider.provider_type,
                        None,
                        &raw_key,
                        normalized_auth_config.as_ref(),
                        &mut record,
                    ));
                }
                if existing_key_index.is_none() || merge_mode != AdminImportMergeMode::Skip {
                    invalid!(normalize_json_object(
                        imported_key.global_priority_by_format.clone(),
                        "global_priority_by_format",
                    ));
                    invalid!(normalize_json_object(
                        imported_key.fingerprint.clone(),
                        "fingerprint",
                    ));
                }
                if let Some(index) = existing_key_index {
                    existing_keys[index] = record;
                } else {
                    existing_keys.push(record);
                }
            }

            let imported_models = routed!(parse_admin_system_config_nested_array::<
                ImportedProviderModel,
            >(raw_provider, "models"));
            let mut existing_models_by_name = match models_by_provider.remove(&provider_name) {
                Some(models) => models,
                None => self
                    .list_all_admin_provider_models_for_system_transfer(&provider.id)
                    .await?
                    .into_iter()
                    .map(|model| {
                        (
                            model.provider_model_name.clone(),
                            (model.id.clone(), Some(model)),
                        )
                    })
                    .collect::<BTreeMap<_, _>>(),
            };
            for imported_model_item in imported_models {
                let imported_model = imported_model_item.value;
                let Some(global_model_name) = imported_model
                    .global_model_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                else {
                    continue;
                };
                let Some((global_model_id, _)) = global_models_by_name.get(global_model_name)
                else {
                    continue;
                };
                let provider_model_name = invalid!(trim_required(
                    &imported_model.provider_model_name,
                    "provider_model_name",
                ));
                if existing_models_by_name.contains_key(&provider_model_name) {
                    if merge_mode == AdminImportMergeMode::Error {
                        return Ok(Err(invalid_request(format!(
                            "Model '{provider_model_name}' 已存在于 Provider '{provider_name}'"
                        ))));
                    }
                    if merge_mode == AdminImportMergeMode::Skip {
                        continue;
                    }
                }
                let existing_model = existing_models_by_name
                    .get(&provider_model_name)
                    .and_then(|(_, model)| model.as_ref());
                invalid!(build_import_provider_model_record(
                    &provider.id,
                    existing_models_by_name
                        .get(&provider_model_name)
                        .map(|(id, _)| id.as_str()),
                    existing_model,
                    global_model_id,
                    &imported_model,
                    credentials_not_exported,
                ));
                existing_models_by_name
                    .entry(provider_model_name)
                    .or_insert_with(|| (Uuid::new_v4().to_string(), None));
            }

            providers_by_name.insert(provider_name.clone(), provider);
            endpoints_by_provider.insert(provider_name.clone(), existing_endpoints_by_format);
            keys_by_provider.insert(provider_name.clone(), existing_keys);
            models_by_provider.insert(provider_name, existing_models_by_name);
        }

        if let Some(imported_ldap) = imported_ldap
            .as_ref()
            .filter(|_| self.has_auth_module_writer())
        {
            let ldap_config = &imported_ldap.value;
            let existing = self.get_ldap_module_config().await?;
            let server_url = invalid!(trim_required(&ldap_config.server_url, "LDAP 服务器地址"));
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
                Some(password) => LdapBindPasswordUpdate::Set(invalid!(self
                    .encrypt_ldap_bind_password(&config, &password)
                    .ok_or_else(|| {
                        "LDAP 绑定密码加密失败，请检查 Rust 数据加密配置".to_string()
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
            if existing.is_some() && merge_mode == AdminImportMergeMode::Error {
                return Ok(Err(invalid_request("LDAP 配置已存在")));
            }
        }

        let existing_oauth_providers = self.list_oauth_provider_configs().await?;
        let existing_oauth_by_type = existing_oauth_providers
            .iter()
            .map(|provider| (provider.provider_type.clone(), provider))
            .collect::<BTreeMap<_, _>>();
        let mut oauth_provider_types = existing_oauth_by_type
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>();
        for imported_oauth_item in imported_oauth_providers {
            let oauth_provider = invalid!(normalize_legacy_imported_oauth_provider(
                imported_oauth_item.value.clone(),
                source_version,
            ));
            let provider_type = invalid!(trim_required(
                &oauth_provider.provider_type,
                "provider_type",
            ));
            if oauth_provider_types.contains(&provider_type) {
                match merge_mode {
                    AdminImportMergeMode::Skip => continue,
                    AdminImportMergeMode::Error => {
                        return Ok(Err(invalid_request(format!(
                            "OAuth Provider '{provider_type}' 已存在"
                        ))));
                    }
                    AdminImportMergeMode::Overwrite => {}
                }
            }
            // Construct and validate the complete record before sealing the secret.  The
            // envelope binding includes client_id, redirect URI, and endpoint overrides;
            // sealing against provider_type alone would allow a secret to be replayed after
            // those fields change.
            let mut record = invalid!(build_imported_oauth_provider_record(
                &oauth_provider,
                EncryptedSecretUpdate::Preserve,
            ));
            let client_secret_update = match oauth_provider.client_secret.as_deref().map(str::trim)
            {
                Some(secret) if is_imported_redacted_secret(secret) => {
                    EncryptedSecretUpdate::Preserve
                }
                Some(secret) if !secret.is_empty() => EncryptedSecretUpdate::Set(invalid!(
                    crate::api::handlers::shared::seal_identity_oauth_provider_client_secret(
                        self.as_ref(),
                        &record,
                        secret,
                    )
                    .map_err(str::to_string)
                )),
                _ => EncryptedSecretUpdate::Preserve,
            };
            record.client_secret_encrypted = client_secret_update;
            if matches!(
                &record.client_secret_encrypted,
                EncryptedSecretUpdate::Preserve
            ) {
                if let Some(existing) = existing_oauth_by_type.get(&provider_type) {
                    if existing
                        .client_secret_encrypted
                        .as_deref()
                        .is_some_and(|value| !value.trim().is_empty())
                    {
                        let binding_matches = invalid!(
                            crate::api::handlers::shared::identity_oauth_provider_secret_binding_matches(
                                existing, &record,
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
            oauth_provider_types.insert(provider_type);
        }

        let mut referral_settings = serde_json::Map::new();
        for imported_config_item in imported_system_configs {
            let config = &imported_config_item.value;
            let normalized_key = normalize_imported_system_config_key(&config.key);
            if credentials_not_exported
                && (is_sensitive_admin_system_config_key(&normalized_key)
                    || is_interactive_export_private_system_config_key(&normalized_key))
            {
                continue;
            }
            let exists = existing_system_config_keys.contains(&normalized_key);
            match (exists, merge_mode) {
                (true, AdminImportMergeMode::Skip) => continue,
                (true, AdminImportMergeMode::Error) => {
                    return Ok(Err(invalid_request(format!(
                        "SystemConfig '{normalized_key}' 已存在"
                    ))));
                }
                _ => {}
            }
            let request_body = serde_json::to_vec(&json!({
                "value": config.value,
                "description": config.description,
            }))
            .map_err(|err| GatewayError::Internal(err.to_string()))?;
            let update = routed!(parse_admin_system_config_update(&config.key, &request_body));
            if crate::AppState::is_referral_settings_key(&normalized_key) {
                referral_settings.insert(update.normalized_key.clone(), update.value.clone());
            }
            if is_sensitive_admin_system_config_key(&update.normalized_key)
                && update.value.as_str().is_some_and(|raw| !raw.is_empty())
            {
                let Some(_) = self.encrypt_system_config_secret(
                    &update.normalized_key,
                    update
                        .value
                        .as_str()
                        .expect("sensitive imported config value was a string"),
                ) else {
                    return Ok(Err((
                        http::StatusCode::SERVICE_UNAVAILABLE,
                        json!({ "detail": "系统配置写入需要可用的加密密钥" }),
                    )));
                };
            }
            existing_system_config_keys.insert(normalized_key);
        }

        if !referral_settings.is_empty() {
            self.app()
                .validate_referral_settings_overlay(&referral_settings)
                .await?;
        }
        Ok(Ok(document))
    }
}
