use super::AdminAppState;
use crate::api::handlers::admin::provider::shared::payloads::{
    AdminImportProviderModelsRequest, AdminProviderModelCreateRequest,
    AdminProviderModelUpdatePatch,
};
use crate::api::handlers::admin::shared::{normalize_json_array, normalize_json_object};
use crate::GatewayError;
use aether_admin::provider::{
    models as admin_provider_models_pure, models_write as admin_provider_models_write_pure,
};
use aether_data_contracts::repository::global_models::{
    AdminModelAssignment, AdminModelImport, AdminModelImportIds, ModelAssignmentOutcome,
    StoredAdminProviderModel, UpsertAdminProviderModelRecord,
};
use axum::http;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

const ADMIN_MODEL_DATA_UNAVAILABLE_DETAIL: &str = "Model data temporarily unavailable";

fn admin_model_repository_error(operation: &'static str) -> String {
    tracing::error!(
        event_name = "admin_model_repository_error",
        operation,
        error_category = "repository_unavailable",
        "admin model repository operation failed"
    );
    ADMIN_MODEL_DATA_UNAVAILABLE_DETAIL.to_string()
}

fn normalize_provider_model_mapping_scopes(
    value: Option<serde_json::Value>,
) -> Option<serde_json::Value> {
    let Some(mut value) = value else {
        return None;
    };
    let Some(items) = value.as_array_mut() else {
        return Some(value);
    };
    for item in items {
        let Some(object) = item.as_object_mut() else {
            continue;
        };
        normalize_provider_model_mapping_string_array_field(
            object,
            "api_formats",
            crate::execution::serving::normalize_api_format_alias,
        );
        normalize_provider_model_mapping_string_array_field(object, "endpoint_ids", |value| {
            value.trim().to_string()
        });
        normalize_provider_model_mapping_string_array_field(object, "operations", |value| {
            value.trim().to_ascii_lowercase()
        });
    }
    Some(value)
}

fn normalize_provider_model_mapping_string_array_field(
    object: &mut serde_json::Map<String, serde_json::Value>,
    field: &str,
    normalize: impl Fn(&str) -> String,
) {
    let Some(array) = object.get(field).and_then(serde_json::Value::as_array) else {
        return;
    };
    let mut seen = BTreeSet::new();
    let normalized = array
        .iter()
        .filter_map(serde_json::Value::as_str)
        .map(normalize)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .filter(|value| seen.insert(value.clone()))
        .map(serde_json::Value::String)
        .collect::<Vec<_>>();
    if normalized.is_empty() {
        object.remove(field);
    } else {
        object.insert(field.to_string(), serde_json::Value::Array(normalized));
    }
}

impl<'a> AdminAppState<'a> {
    pub(crate) async fn admin_provider_model_name_exists(
        &self,
        provider_id: &str,
        provider_model_name: &str,
        exclude_model_id: Option<&str>,
    ) -> Result<bool, GatewayError> {
        let target = provider_model_name.trim();
        if target.is_empty() {
            return Ok(false);
        }
        let existing = self
            .app
            .provider_model_ids_by_name(provider_id, &[target.to_owned()])
            .await?;
        Ok(existing
            .get(target)
            .is_some_and(|id| Some(id.as_str()) != exclude_model_id))
    }

    pub(crate) async fn provider_model_ids_by_name(
        &self,
        provider_id: &str,
        names: &[String],
    ) -> Result<BTreeMap<String, String>, GatewayError> {
        self.app
            .provider_model_ids_by_name(provider_id, names)
            .await
    }

    pub(crate) async fn resolve_admin_global_model_by_id_or_err(
        &self,
        global_model_id: &str,
    ) -> Result<aether_data_contracts::repository::global_models::StoredAdminGlobalModel, String>
    {
        self.get_admin_global_model_by_id(global_model_id)
            .await
            .map_err(|_| admin_model_repository_error("resolve_global_model_by_id"))?
            .ok_or_else(|| format!("GlobalModel {global_model_id} 不存在"))
    }

    pub(crate) async fn build_admin_provider_available_source_models_payload(
        &self,
        provider_id: &str,
    ) -> Option<serde_json::Value> {
        if !self.has_global_model_data_reader() || !self.has_provider_catalog_data_reader() {
            return None;
        }
        let provider = self
            .read_provider_catalog_providers_by_ids(&[provider_id.to_string()])
            .await
            .ok()?
            .into_iter()
            .next()?;
        let models = self
            .list_admin_provider_available_source_models(&provider.id)
            .await
            .ok()?;
        Some(
            admin_provider_models_pure::build_admin_provider_available_source_models_payload(
                models,
            ),
        )
    }

    pub(crate) async fn build_admin_provider_model_create_record(
        &self,
        provider_id: &str,
        payload: AdminProviderModelCreateRequest,
        existing_names: Option<&BTreeMap<String, String>>,
    ) -> Result<UpsertAdminProviderModelRecord, String> {
        let provider_model_name =
            admin_provider_models_write_pure::normalize_required_trimmed_string(
                &payload.provider_model_name,
                "provider_model_name",
            )?;
        let exists = match existing_names {
            Some(ids) => ids.contains_key(&provider_model_name),
            None => self
                .admin_provider_model_name_exists(provider_id, &provider_model_name, None)
                .await
                .map_err(|_| admin_model_repository_error("check_provider_model_name"))?,
        };
        if exists {
            return Err(format!("模型 '{provider_model_name}' 已存在"));
        }
        let global_model_id = admin_provider_models_write_pure::normalize_required_trimmed_string(
            &payload.global_model_id,
            "global_model_id",
        )?;
        // Bulk creation validates all referenced IDs in the write transaction.
        if existing_names.is_none() {
            self.resolve_admin_global_model_by_id_or_err(&global_model_id)
                .await?;
        }
        let price_per_request = admin_provider_models_write_pure::normalize_optional_price(
            payload.price_per_request,
            "price_per_request",
        )?;
        let tiered_pricing = normalize_json_object(payload.tiered_pricing, "tiered_pricing")?;
        let provider_model_mappings = normalize_provider_model_mapping_scopes(
            normalize_json_array(payload.provider_model_mappings, "provider_model_mappings")?,
        );
        let config = normalize_json_object(payload.config, "config")?;
        admin_provider_models_write_pure::build_admin_provider_model_create_record(
            Uuid::new_v4().to_string(),
            provider_id.to_string(),
            global_model_id,
            provider_model_name,
            provider_model_mappings,
            price_per_request,
            tiered_pricing,
            payload.supports_vision,
            payload.supports_function_calling,
            payload.supports_streaming,
            payload.supports_extended_thinking,
            payload.supports_image_generation,
            payload.is_active,
            config,
        )
    }

    pub(crate) async fn build_admin_provider_model_update_record(
        &self,
        existing: &StoredAdminProviderModel,
        patch: AdminProviderModelUpdatePatch,
    ) -> Result<UpsertAdminProviderModelRecord, String> {
        let (fields, payload) = patch.into_parts();
        let provider_model_name = if fields.contains("provider_model_name") {
            let Some(name) = payload.provider_model_name.as_deref() else {
                return Err(if fields.is_null("provider_model_name") {
                    "provider_model_name 不能为空".to_string()
                } else {
                    "provider_model_name 必须是字符串".to_string()
                });
            };
            let name = admin_provider_models_write_pure::normalize_required_trimmed_string(
                name,
                "provider_model_name",
            )?;
            if self
                .admin_provider_model_name_exists(&existing.provider_id, &name, Some(&existing.id))
                .await
                .map_err(|_| admin_model_repository_error("check_provider_model_name"))?
            {
                return Err(format!("模型 '{name}' 已存在"));
            }
            name
        } else {
            existing.provider_model_name.clone()
        };

        let global_model_id = if fields.contains("global_model_id") {
            let Some(global_model_id) = payload.global_model_id.as_deref() else {
                return Err(if fields.is_null("global_model_id") {
                    "global_model_id 不能为空".to_string()
                } else {
                    "global_model_id 必须是字符串".to_string()
                });
            };
            let global_model_id =
                admin_provider_models_write_pure::normalize_required_trimmed_string(
                    global_model_id,
                    "global_model_id",
                )?;
            self.resolve_admin_global_model_by_id_or_err(&global_model_id)
                .await?;
            global_model_id
        } else {
            existing.global_model_id.clone()
        };

        let price_per_request = if fields.contains("price_per_request") {
            admin_provider_models_write_pure::normalize_optional_price(
                payload.price_per_request,
                "price_per_request",
            )?
        } else {
            existing.price_per_request
        };
        let tiered_pricing = if fields.contains("tiered_pricing") {
            normalize_json_object(payload.tiered_pricing, "tiered_pricing")?
        } else {
            existing.tiered_pricing.clone()
        };
        let provider_model_mappings = if fields.contains("provider_model_mappings") {
            normalize_provider_model_mapping_scopes(normalize_json_array(
                payload.provider_model_mappings,
                "provider_model_mappings",
            )?)
        } else {
            existing.provider_model_mappings.clone()
        };
        let config = if fields.contains("config") {
            normalize_json_object(payload.config, "config")?
        } else {
            existing.config.clone()
        };

        admin_provider_models_write_pure::build_admin_provider_model_update_record(
            existing,
            global_model_id,
            provider_model_name,
            provider_model_mappings,
            price_per_request,
            tiered_pricing,
            if fields.contains("supports_vision") {
                payload.supports_vision
            } else {
                existing.supports_vision
            },
            if fields.contains("supports_function_calling") {
                payload.supports_function_calling
            } else {
                existing.supports_function_calling
            },
            if fields.contains("supports_streaming") {
                payload.supports_streaming
            } else {
                existing.supports_streaming
            },
            if fields.contains("supports_extended_thinking") {
                payload.supports_extended_thinking
            } else {
                existing.supports_extended_thinking
            },
            if fields.contains("supports_image_generation") {
                payload.supports_image_generation
            } else {
                existing.supports_image_generation
            },
            payload.is_active.unwrap_or(existing.is_active),
            payload.is_available.unwrap_or(existing.is_available),
            config,
        )
    }

    pub(crate) async fn build_admin_import_provider_models_payload(
        &self,
        provider_id: &str,
        payload: AdminImportProviderModelsRequest,
    ) -> Result<serde_json::Value, String> {
        let tiered_pricing = normalize_json_object(payload.tiered_pricing, "tiered_pricing")?;

        let mut valid_names = Vec::new();
        let mut candidates = BTreeMap::new();
        let mut errors = Vec::new();
        for raw in payload.model_ids {
            match admin_provider_models_write_pure::normalize_admin_import_model_id(&raw) {
                Ok(name) => {
                    candidates
                        .entry(name.clone())
                        .or_insert_with(|| AdminModelImportIds {
                            global_model_id: Uuid::new_v4().to_string(),
                            provider_model_id: Uuid::new_v4().to_string(),
                        });
                    valid_names.push(name);
                }
                Err(detail) => {
                    let raw = raw.trim();
                    errors.push(json!({
                        "model_id": if raw.is_empty() { "<empty>" } else { raw },
                        "error": detail,
                    }));
                }
            }
        }
        let mut success = Vec::with_capacity(valid_names.len());
        if !valid_names.is_empty() {
            let request = AdminModelImport {
                provider_id: provider_id.to_owned(),
                candidates,
                price_per_request: payload.price_per_request,
                default_tiered_pricing: tiered_pricing.clone().unwrap_or_else(
                    admin_provider_models_write_pure::default_admin_import_tiered_pricing,
                ),
                tiered_pricing,
            };
            request.validate().map_err(|err| err.to_string())?;
            let imported = self
                .app
                .import_admin_models(&request)
                .await
                .map_err(|_| admin_model_repository_error("import_provider_models"))?;
            // Preserve the original one-result-per-valid-input contract. Only
            // the first occurrence can claim it created the global model.
            let mut reported = BTreeSet::new();
            for name in &valid_names {
                let row = imported
                    .get(name)
                    .ok_or_else(|| admin_model_repository_error("import_result"))?;
                success.push(json!({
                    "model_id": name,
                    "global_model_id": row.global_model_id,
                    "global_model_name": row.global_model_name,
                    "provider_model_id": row.provider_model_id,
                    "created_global_model": row.created_global_model && reported.insert(name),
                }));
            }
        }

        Ok(json!({
            "batch": aether_admin::console::BatchSummary::new(success.len(), errors.len(), 0),
            "success": success,
            "errors": errors,
        }))
    }

    pub(crate) async fn assign_admin_provider_models(
        &self,
        assignments: &[AdminModelAssignment],
        create_models: bool,
    ) -> Result<Vec<ModelAssignmentOutcome>, String> {
        self.app
            .assign_admin_provider_models(assignments, create_models)
            .await
            .map_err(|_| admin_model_repository_error("assign_provider_models"))
    }

    pub(crate) async fn build_admin_batch_assign_global_models_payload(
        &self,
        provider_id: &str,
        global_model_ids: Vec<String>,
    ) -> Result<serde_json::Value, String> {
        let mut seen = BTreeSet::new();
        let assignments = global_model_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty() && seen.insert(*id))
            .map(|id| AdminModelAssignment {
                provider_model_id: Uuid::new_v4().to_string(),
                provider_id: provider_id.to_string(),
                global_model_id: id.to_string(),
            })
            .collect::<Vec<_>>();
        let outcomes = self
            .assign_admin_provider_models(&assignments, true)
            .await?;
        let mut success = Vec::new();
        let mut errors = Vec::new();
        for (row, outcome) in assignments.into_iter().zip(outcomes) {
            match admin_provider_models_write_pure::assigned_global_model_name(
                &row.global_model_id,
                outcome,
            ) {
                Ok(name) => success.push(json!({
                    "global_model_id": row.global_model_id,
                    "global_model_name": name,
                    "provider_model_id": row.provider_model_id,
                })),
                Err(error) => errors.push(json!({
                    "global_model_id": row.global_model_id,
                    "error": error,
                })),
            }
        }
        Ok(json!({
            "batch": aether_admin::console::BatchSummary::for_inputs(global_model_ids.len(), success.len(), errors.len()),
            "success": success,
            "errors": errors,
        }))
    }

    pub(crate) async fn read_admin_external_models_cache(
        &self,
        request_id: &str,
    ) -> Result<Option<serde_json::Value>, GatewayError> {
        crate::api::handlers::admin::model::read_admin_external_models_cache(self, request_id).await
    }

    pub(crate) async fn build_admin_external_models_config_payload(
        &self,
    ) -> Result<serde_json::Value, GatewayError> {
        crate::api::handlers::admin::model::build_admin_external_models_config_payload(self).await
    }

    pub(crate) async fn apply_admin_external_models_config_update(
        &self,
        request_body: &axum::body::Bytes,
    ) -> Result<Result<serde_json::Value, (http::StatusCode, serde_json::Value)>, GatewayError>
    {
        crate::api::handlers::admin::model::apply_admin_external_models_config_update(
            self,
            request_body,
        )
        .await
    }

    pub(crate) async fn clear_admin_external_models_cache(
        &self,
    ) -> Result<serde_json::Value, GatewayError> {
        crate::api::handlers::admin::model::clear_admin_external_models_cache(self).await
    }

    pub(crate) async fn list_admin_provider_models(
        &self,
        query: &aether_data_contracts::repository::global_models::AdminProviderModelListQuery,
    ) -> Result<
        Vec<aether_data_contracts::repository::global_models::StoredAdminProviderModel>,
        GatewayError,
    > {
        self.app.list_admin_provider_models(query).await
    }

    pub(crate) async fn list_admin_provider_available_source_models(
        &self,
        provider_id: &str,
    ) -> Result<
        Vec<aether_data_contracts::repository::global_models::StoredAdminProviderModel>,
        GatewayError,
    > {
        self.app
            .list_admin_provider_available_source_models(provider_id)
            .await
    }

    pub(crate) async fn list_admin_provider_models_by_provider_ids(
        &self,
        provider_ids: &[String],
    ) -> Result<
        Vec<aether_data_contracts::repository::global_models::StoredAdminProviderModel>,
        GatewayError,
    > {
        self.app
            .list_admin_provider_models_by_provider_ids(provider_ids)
            .await
    }

    pub(crate) async fn get_admin_provider_model(
        &self,
        provider_id: &str,
        model_id: &str,
    ) -> Result<
        Option<aether_data_contracts::repository::global_models::StoredAdminProviderModel>,
        GatewayError,
    > {
        self.app
            .get_admin_provider_model(provider_id, model_id)
            .await
    }

    pub(crate) async fn get_admin_global_model_by_id(
        &self,
        global_model_id: &str,
    ) -> Result<
        Option<aether_data_contracts::repository::global_models::StoredAdminGlobalModel>,
        GatewayError,
    > {
        self.app.get_admin_global_model_by_id(global_model_id).await
    }

    pub(crate) async fn get_admin_global_model_by_name(
        &self,
        model_name: &str,
    ) -> Result<
        Option<aether_data_contracts::repository::global_models::StoredAdminGlobalModel>,
        GatewayError,
    > {
        self.app.get_admin_global_model_by_name(model_name).await
    }

    pub(crate) async fn create_admin_provider_models(
        &self,
        records: &[UpsertAdminProviderModelRecord],
    ) -> Result<
        aether_data_contracts::repository::global_models::ProviderModelsCreation,
        GatewayError,
    > {
        self.app.create_admin_provider_models(records).await
    }

    pub(crate) async fn create_admin_provider_model(
        &self,
        record: &aether_data_contracts::repository::global_models::UpsertAdminProviderModelRecord,
    ) -> Result<
        Option<aether_data_contracts::repository::global_models::StoredAdminProviderModel>,
        GatewayError,
    > {
        self.app.create_admin_provider_model(record).await
    }

    pub(crate) async fn update_admin_provider_model(
        &self,
        record: &aether_data_contracts::repository::global_models::UpsertAdminProviderModelRecord,
    ) -> Result<
        Option<aether_data_contracts::repository::global_models::StoredAdminProviderModel>,
        GatewayError,
    > {
        self.app.update_admin_provider_model(record).await
    }

    pub(crate) async fn delete_admin_provider_models(
        &self,
        model_providers: &std::collections::BTreeMap<String, String>,
    ) -> Result<Vec<String>, GatewayError> {
        self.app.delete_admin_provider_models(model_providers).await
    }

    pub(crate) async fn delete_admin_provider_model(
        &self,
        provider_id: &str,
        model_id: &str,
    ) -> Result<bool, GatewayError> {
        self.app
            .delete_admin_provider_model(provider_id, model_id)
            .await
    }

    pub(crate) async fn create_admin_global_model(
        &self,
        record: &aether_data_contracts::repository::global_models::CreateAdminGlobalModelRecord,
    ) -> Result<
        Option<aether_data_contracts::repository::global_models::StoredAdminGlobalModel>,
        GatewayError,
    > {
        self.app.create_admin_global_model(record).await
    }

    pub(crate) async fn list_admin_global_model_options(
        &self,
        query: &aether_data_contracts::repository::global_models::AdminGlobalModelListQuery,
    ) -> Result<
        aether_data_contracts::repository::global_models::StoredAdminGlobalModelPage<
            aether_data_contracts::repository::global_models::StoredAdminGlobalModelOption,
        >,
        GatewayError,
    > {
        self.app.list_admin_global_model_options(query).await
    }

    pub(crate) async fn list_admin_global_models(
        &self,
        query: &aether_data_contracts::repository::global_models::AdminGlobalModelListQuery,
    ) -> Result<
        aether_data_contracts::repository::global_models::StoredAdminGlobalModelPage,
        GatewayError,
    > {
        self.app.list_admin_global_models(query).await
    }

    pub(crate) async fn list_admin_provider_models_by_global_model_id(
        &self,
        global_model_id: &str,
    ) -> Result<
        Vec<aether_data_contracts::repository::global_models::StoredAdminProviderModel>,
        GatewayError,
    > {
        self.app
            .list_admin_provider_models_by_global_model_id(global_model_id)
            .await
    }

    pub(crate) async fn update_admin_global_model(
        &self,
        record: &aether_data_contracts::repository::global_models::UpdateAdminGlobalModelRecord,
    ) -> Result<
        Option<aether_data_contracts::repository::global_models::StoredAdminGlobalModel>,
        GatewayError,
    > {
        self.app.update_admin_global_model(record).await
    }

    pub(crate) async fn delete_admin_global_models(
        &self,
        ids: &[String],
    ) -> Result<Vec<String>, GatewayError> {
        self.app.delete_admin_global_models(ids).await
    }

    pub(crate) async fn delete_admin_global_model(
        &self,
        global_model_id: &str,
    ) -> Result<bool, GatewayError> {
        self.app.delete_admin_global_model(global_model_id).await
    }
}
