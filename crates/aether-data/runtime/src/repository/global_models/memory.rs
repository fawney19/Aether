use aether_data_contracts::repository::global_models::{
    AdminModelImport, ImportedAdminModel, ProviderModelsCreation, StoredAdminGlobalModelOption,
};
use std::collections::BTreeMap;
use std::sync::RwLock;

use async_trait::async_trait;

use super::{
    AdminGlobalModelListQuery, AdminModelAssignment, AdminProviderModelListQuery,
    CreateAdminGlobalModelRecord, GlobalModelReadRepository, GlobalModelSnapshot,
    GlobalModelWriteRepository, ModelAssignmentOutcome, PublicCatalogModelListQuery,
    PublicCatalogModelSearchQuery, PublicGlobalModelQuery, StoredAdminGlobalModel,
    StoredAdminGlobalModelPage, StoredAdminProviderModel, StoredProviderActiveGlobalModel,
    StoredProviderModelStats, StoredPublicCatalogModel, StoredPublicGlobalModel,
    StoredPublicGlobalModelPage, UpdateAdminGlobalModelRecord, UpsertAdminProviderModelRecord,
};
use crate::DataLayerError;

#[derive(Debug, Default)]
pub struct InMemoryGlobalModelReadRepository {
    items: RwLock<Vec<StoredPublicGlobalModel>>,
    admin_global_model_items: RwLock<Vec<StoredAdminGlobalModel>>,
    public_catalog_items: RwLock<Vec<StoredPublicCatalogModel>>,
    admin_provider_model_items: RwLock<Vec<StoredAdminProviderModel>>,
    provider_model_stats: RwLock<Vec<StoredProviderModelStats>>,
    active_global_model_refs: RwLock<Vec<StoredProviderActiveGlobalModel>>,
}

impl InMemoryGlobalModelReadRepository {
    pub fn seed<I>(items: I) -> Self
    where
        I: IntoIterator<Item = StoredPublicGlobalModel>,
    {
        Self {
            items: RwLock::new(items.into_iter().collect()),
            admin_global_model_items: RwLock::new(Vec::new()),
            public_catalog_items: RwLock::new(Vec::new()),
            admin_provider_model_items: RwLock::new(Vec::new()),
            provider_model_stats: RwLock::new(Vec::new()),
            active_global_model_refs: RwLock::new(Vec::new()),
        }
    }

    pub fn with_public_catalog_models<I>(self, items: I) -> Self
    where
        I: IntoIterator<Item = StoredPublicCatalogModel>,
    {
        *self
            .public_catalog_items
            .write()
            .expect("public catalog model repository lock") = items.into_iter().collect();
        self
    }

    pub fn with_provider_model_stats<I>(self, items: I) -> Self
    where
        I: IntoIterator<Item = StoredProviderModelStats>,
    {
        *self
            .provider_model_stats
            .write()
            .expect("provider model stats repository lock") = items.into_iter().collect();
        self
    }

    pub fn with_admin_provider_models<I>(self, items: I) -> Self
    where
        I: IntoIterator<Item = StoredAdminProviderModel>,
    {
        *self
            .admin_provider_model_items
            .write()
            .expect("admin provider model repository lock") = items.into_iter().collect();
        self
    }

    pub fn with_active_global_model_refs<I>(self, items: I) -> Self
    where
        I: IntoIterator<Item = StoredProviderActiveGlobalModel>,
    {
        *self
            .active_global_model_refs
            .write()
            .expect("active global model repository lock") = items.into_iter().collect();
        self
    }

    pub fn with_admin_global_models<I>(self, items: I) -> Self
    where
        I: IntoIterator<Item = StoredAdminGlobalModel>,
    {
        *self
            .admin_global_model_items
            .write()
            .expect("admin global model repository lock") = items.into_iter().collect();
        self
    }

    fn snapshot(&self) -> GlobalModelSnapshot {
        GlobalModelSnapshot::seed(
            self.items
                .read()
                .expect("global model repository lock")
                .clone(),
        )
        .with_admin_global_models(
            self.admin_global_model_items
                .read()
                .expect("admin global model repository lock")
                .clone(),
        )
        .with_public_catalog_models(
            self.public_catalog_items
                .read()
                .expect("public catalog model repository lock")
                .clone(),
        )
        .with_admin_provider_models(
            self.admin_provider_model_items
                .read()
                .expect("admin provider model repository lock")
                .clone(),
        )
        .with_provider_model_stats(
            self.provider_model_stats
                .read()
                .expect("provider model stats repository lock")
                .clone(),
        )
        .with_active_global_model_refs(
            self.active_global_model_refs
                .read()
                .expect("active global model repository lock")
                .clone(),
        )
    }
}

#[async_trait]
impl GlobalModelReadRepository for InMemoryGlobalModelReadRepository {
    async fn list_public_models(
        &self,
        query: &PublicGlobalModelQuery,
    ) -> Result<StoredPublicGlobalModelPage, DataLayerError> {
        Ok(self.snapshot().list_public_models(query))
    }

    async fn get_public_model_by_name(
        &self,
        model_name: &str,
    ) -> Result<Option<StoredPublicGlobalModel>, DataLayerError> {
        Ok(self.snapshot().get_public_model_by_name(model_name))
    }

    async fn list_public_catalog_models(
        &self,
        query: &PublicCatalogModelListQuery,
    ) -> Result<Vec<StoredPublicCatalogModel>, DataLayerError> {
        Ok(self.snapshot().list_public_catalog_models(query))
    }

    async fn search_public_catalog_models(
        &self,
        query: &PublicCatalogModelSearchQuery,
    ) -> Result<Vec<StoredPublicCatalogModel>, DataLayerError> {
        Ok(self.snapshot().search_public_catalog_models(query))
    }

    async fn list_admin_global_models(
        &self,
        query: &AdminGlobalModelListQuery,
    ) -> Result<StoredAdminGlobalModelPage, DataLayerError> {
        Ok(self.snapshot().list_admin_global_models(query))
    }

    async fn list_admin_global_model_options(
        &self,
        query: &AdminGlobalModelListQuery,
    ) -> Result<StoredAdminGlobalModelPage<StoredAdminGlobalModelOption>, DataLayerError> {
        let globals = self
            .admin_global_model_items
            .read()
            .expect("global models lock");
        let search = query
            .search
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let mut rows = globals
            .iter()
            .filter(|model| query.is_active.is_none_or(|v| model.is_active == v))
            .filter(|model| {
                search.is_empty()
                    || model.name.to_ascii_lowercase().contains(&search)
                    || model.display_name.to_ascii_lowercase().contains(&search)
            })
            .collect::<Vec<_>>();
        rows.sort_by(|l, r| l.name.cmp(&r.name).then_with(|| l.id.cmp(&r.id)));
        let total = rows.len();
        let items = rows
            .into_iter()
            .skip(query.offset)
            .take(query.limit)
            .map(|model| StoredAdminGlobalModelOption {
                id: model.id.clone(),
                name: model.name.clone(),
                display_name: model.display_name.clone(),
                is_active: model.is_active,
            })
            .collect();
        Ok(StoredAdminGlobalModelPage { items, total })
    }

    async fn provider_model_ids_by_name(
        &self,
        provider_id: &str,
        names: &[String],
    ) -> Result<BTreeMap<String, String>, DataLayerError> {
        let selected = names.iter().collect::<std::collections::BTreeSet<_>>();
        Ok(self
            .admin_provider_model_items
            .read()
            .expect("provider models lock")
            .iter()
            .filter(|m| m.provider_id == provider_id && selected.contains(&m.provider_model_name))
            .map(|m| (m.provider_model_name.clone(), m.id.clone()))
            .collect())
    }

    async fn list_admin_provider_models(
        &self,
        query: &AdminProviderModelListQuery,
    ) -> Result<Vec<StoredAdminProviderModel>, DataLayerError> {
        Ok(self.snapshot().list_admin_provider_models(query))
    }

    async fn list_admin_provider_models_by_provider_ids(
        &self,
        provider_ids: &[String],
    ) -> Result<Vec<StoredAdminProviderModel>, DataLayerError> {
        if provider_ids.is_empty() {
            return Ok(Vec::new());
        }
        Ok(self
            .snapshot()
            .list_admin_provider_models_by_provider_ids(provider_ids))
    }

    async fn get_admin_provider_model(
        &self,
        provider_id: &str,
        model_id: &str,
    ) -> Result<Option<StoredAdminProviderModel>, DataLayerError> {
        Ok(self
            .snapshot()
            .get_admin_provider_model(provider_id, model_id))
    }

    async fn list_admin_provider_available_source_models(
        &self,
        provider_id: &str,
    ) -> Result<Vec<StoredAdminProviderModel>, DataLayerError> {
        Ok(self
            .snapshot()
            .list_admin_provider_available_source_models(provider_id))
    }

    async fn get_admin_global_model_by_id(
        &self,
        global_model_id: &str,
    ) -> Result<Option<StoredAdminGlobalModel>, DataLayerError> {
        Ok(self
            .snapshot()
            .get_admin_global_model_by_id(global_model_id))
    }

    async fn get_admin_global_model_by_name(
        &self,
        model_name: &str,
    ) -> Result<Option<StoredAdminGlobalModel>, DataLayerError> {
        Ok(self.snapshot().get_admin_global_model_by_name(model_name))
    }

    async fn list_admin_provider_models_by_global_model_id(
        &self,
        global_model_id: &str,
    ) -> Result<Vec<StoredAdminProviderModel>, DataLayerError> {
        Ok(self
            .snapshot()
            .list_admin_provider_models_by_global_model_id(global_model_id))
    }

    async fn list_provider_model_stats(
        &self,
        provider_ids: &[String],
    ) -> Result<Vec<StoredProviderModelStats>, DataLayerError> {
        Ok(self.snapshot().list_provider_model_stats(provider_ids))
    }

    async fn list_active_global_model_ids_by_provider_ids(
        &self,
        provider_ids: &[String],
    ) -> Result<Vec<StoredProviderActiveGlobalModel>, DataLayerError> {
        Ok(self
            .snapshot()
            .list_active_global_model_ids_by_provider_ids(provider_ids))
    }
}

fn stored_provider_model(
    record: &UpsertAdminProviderModelRecord,
    global_model: &StoredAdminGlobalModel,
) -> Result<StoredAdminProviderModel, DataLayerError> {
    StoredAdminProviderModel::new(
        record.id.clone(),
        record.provider_id.clone(),
        record.global_model_id.clone(),
        record.provider_model_name.clone(),
        record.provider_model_mappings.clone(),
        record.price_per_request,
        record.tiered_pricing.clone(),
        record.supports_vision,
        record.supports_function_calling,
        record.supports_streaming,
        record.supports_extended_thinking,
        record.supports_image_generation,
        record.is_active,
        record.is_available,
        record.config.clone(),
        Some(1_711_000_000),
        Some(1_711_000_000),
        Some(global_model.name.clone()),
        Some(global_model.display_name.clone()),
        global_model.default_price_per_request,
        global_model.default_tiered_pricing.clone(),
        global_model.supported_capabilities.clone(),
        global_model.config.clone(),
    )
}

#[async_trait]
impl GlobalModelWriteRepository for InMemoryGlobalModelReadRepository {
    async fn import_admin_models(
        &self,
        request: &AdminModelImport,
    ) -> Result<BTreeMap<String, ImportedAdminModel>, DataLayerError> {
        request.validate()?;
        let mut imported = BTreeMap::new();
        if request.candidates.is_empty() {
            return Ok(imported);
        }
        // Match the assignment lock order. Stage every new record before
        // publishing either collection.
        let mut globals = self
            .admin_global_model_items
            .write()
            .expect("global models lock");
        let mut links = self
            .admin_provider_model_items
            .write()
            .expect("provider models lock");
        let global_names: BTreeMap<_, _> = globals.iter().map(|g| (g.name.as_str(), g)).collect();
        let link_names: BTreeMap<_, _> = links
            .iter()
            .filter(|m| m.provider_id == request.provider_id)
            .map(|m| (m.provider_model_name.as_str(), m))
            .collect();
        let mut new_globals = Vec::new();
        let mut new_links = Vec::new();
        for (name, ids) in &request.candidates {
            if let Some(link) = link_names.get(name.as_str()) {
                imported.insert(
                    name.clone(),
                    ImportedAdminModel {
                        global_model_id: link.global_model_id.clone(),
                        global_model_name: link.global_model_name.clone(),
                        provider_model_id: link.id.clone(),
                        created_global_model: false,
                        created_provider_model: false,
                    },
                );
                continue;
            }
            let current = global_names.get(name.as_str()).copied();
            let global = if let Some(existing) = current {
                existing
            } else {
                new_globals.push(StoredAdminGlobalModel::new(
                    ids.global_model_id.clone(),
                    name.clone(),
                    name.clone(),
                    true,
                    request.price_per_request,
                    Some(request.default_tiered_pricing.clone()),
                    None,
                    None,
                    0,
                    0,
                    0,
                    Some(1_711_000_000),
                    Some(1_711_000_000),
                )?);
                new_globals.last().expect("staged global")
            };
            let record = UpsertAdminProviderModelRecord::new(
                ids.provider_model_id.clone(),
                request.provider_id.clone(),
                global.id.clone(),
                name.clone(),
                None,
                request.price_per_request,
                request.tiered_pricing.clone(),
                None,
                None,
                None,
                None,
                None,
                true,
                true,
                None,
            )?;
            new_links.push(stored_provider_model(&record, global)?);
            imported.insert(
                name.clone(),
                ImportedAdminModel {
                    global_model_id: global.id.clone(),
                    global_model_name: Some(global.name.clone()),
                    provider_model_id: ids.provider_model_id.clone(),
                    created_global_model: current.is_none(),
                    created_provider_model: true,
                },
            );
        }
        globals.extend(new_globals);
        links.extend(new_links);
        Ok(imported)
    }

    async fn assign_admin_provider_models(
        &self,
        assignments: &[AdminModelAssignment],
        create_models: bool,
    ) -> Result<Vec<ModelAssignmentOutcome>, DataLayerError> {
        use std::collections::{HashMap, HashSet};

        let globals = self
            .admin_global_model_items
            .read()
            .expect("global models lock");
        let by_id: HashMap<_, _> = globals.iter().map(|gm| (&gm.id, gm)).collect();
        let mut current = self
            .admin_provider_model_items
            .write()
            .expect("provider models lock");
        let mut assigned = HashSet::new();
        let mut names = HashSet::new();
        for row in current.iter() {
            assigned.insert((&row.provider_id, &row.global_model_id));
            names.insert((&row.provider_id, &row.provider_model_name));
        }
        let mut staged = Vec::new();
        let mut outcomes = Vec::with_capacity(assignments.len());
        for row in assignments {
            let Some(gm) = by_id.get(&row.global_model_id) else {
                outcomes.push(ModelAssignmentOutcome::UnknownGlobalModel);
                continue;
            };
            let pair = (&row.provider_id, &row.global_model_id);
            if assigned.contains(&pair) {
                outcomes.push(ModelAssignmentOutcome::AlreadyAssigned);
            } else if !create_models {
                outcomes.push(ModelAssignmentOutcome::CreationDisabled);
            } else if !names.insert((&row.provider_id, &gm.name)) {
                outcomes.push(ModelAssignmentOutcome::NameConflict);
            } else {
                let record = UpsertAdminProviderModelRecord::new(
                    row.provider_model_id.clone(),
                    row.provider_id.clone(),
                    row.global_model_id.clone(),
                    gm.name.clone(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    true,
                    true,
                    None,
                )?;
                staged.push(stored_provider_model(&record, gm)?);
                assigned.insert(pair);
                outcomes.push(ModelAssignmentOutcome::Created {
                    global_model_name: gm.name.clone(),
                });
            }
        }
        current.extend(staged);
        Ok(outcomes)
    }

    async fn create_admin_provider_models(
        &self,
        records: &[UpsertAdminProviderModelRecord],
    ) -> Result<ProviderModelsCreation, DataLayerError> {
        use std::collections::BTreeSet;
        let globals = self
            .admin_global_model_items
            .read()
            .expect("global models lock");
        let mut current = self
            .admin_provider_model_items
            .write()
            .expect("provider models lock");
        let by_id: BTreeMap<_, _> = globals.iter().map(|row| (&row.id, row)).collect();
        let mut names: BTreeSet<_> = current
            .iter()
            .map(|m| (&m.provider_id, &m.provider_model_name))
            .collect();
        let mut created = Vec::new();
        for r in records {
            let Some(global) = by_id.get(&r.global_model_id) else {
                return Ok(ProviderModelsCreation::UnknownGlobalModel(
                    r.global_model_id.clone(),
                ));
            };
            if names.insert((&r.provider_id, &r.provider_model_name)) {
                created.push(stored_provider_model(r, global)?);
            }
        }
        current.extend(created.iter().cloned());
        Ok(ProviderModelsCreation::Created(created))
    }

    async fn create_admin_provider_model(
        &self,
        record: &UpsertAdminProviderModelRecord,
    ) -> Result<Option<StoredAdminProviderModel>, DataLayerError> {
        let global_model = self
            .get_admin_global_model_by_id(&record.global_model_id)
            .await?
            .ok_or_else(|| DataLayerError::UnexpectedValue("global model not found".to_string()))?;

        let stored = stored_provider_model(record, &global_model)?;
        self.admin_provider_model_items
            .write()
            .expect("admin provider model repository lock")
            .push(stored.clone());
        Ok(Some(stored))
    }

    async fn update_admin_provider_model(
        &self,
        record: &UpsertAdminProviderModelRecord,
    ) -> Result<Option<StoredAdminProviderModel>, DataLayerError> {
        let global_model = self
            .get_admin_global_model_by_id(&record.global_model_id)
            .await?
            .ok_or_else(|| DataLayerError::UnexpectedValue("global model not found".to_string()))?;
        let mut items = self
            .admin_provider_model_items
            .write()
            .expect("admin provider model repository lock");
        let Some(existing) = items
            .iter_mut()
            .find(|item| item.id == record.id && item.provider_id == record.provider_id)
        else {
            return Ok(None);
        };
        existing.global_model_id = record.global_model_id.clone();
        existing.provider_model_name = record.provider_model_name.clone();
        existing.provider_model_mappings = record.provider_model_mappings.clone();
        existing.price_per_request = record.price_per_request;
        existing.tiered_pricing = record.tiered_pricing.clone();
        existing.supports_vision = record.supports_vision;
        existing.supports_function_calling = record.supports_function_calling;
        existing.supports_streaming = record.supports_streaming;
        existing.supports_extended_thinking = record.supports_extended_thinking;
        existing.supports_image_generation = record.supports_image_generation;
        existing.is_active = record.is_active;
        existing.is_available = record.is_available;
        existing.config = record.config.clone();
        existing.updated_at_unix_secs = Some(1_711_000_100);
        existing.global_model_name = Some(global_model.name.clone());
        existing.global_model_display_name = Some(global_model.display_name.clone());
        existing.global_model_default_price_per_request = global_model.default_price_per_request;
        existing.global_model_default_tiered_pricing = global_model.default_tiered_pricing.clone();
        existing.global_model_supported_capabilities = global_model.supported_capabilities.clone();
        existing.global_model_config = global_model.config.clone();
        Ok(Some(existing.clone()))
    }

    async fn delete_admin_provider_models(
        &self,
        model_providers: &std::collections::BTreeMap<String, String>,
    ) -> Result<Vec<String>, DataLayerError> {
        let mut items = self
            .admin_provider_model_items
            .write()
            .expect("admin provider model repository lock");
        let mut removed = Vec::new();
        items.retain(|item| {
            if model_providers.get(&item.id) == Some(&item.provider_id) {
                removed.push(item.id.clone());
                false
            } else {
                true
            }
        });
        Ok(removed)
    }

    async fn create_admin_global_model(
        &self,
        record: &CreateAdminGlobalModelRecord,
    ) -> Result<Option<StoredAdminGlobalModel>, DataLayerError> {
        let stored = StoredAdminGlobalModel::new(
            record.id.clone(),
            record.name.clone(),
            record.display_name.clone(),
            record.is_active,
            record.default_price_per_request,
            record.default_tiered_pricing.clone(),
            record.supported_capabilities.clone(),
            record.config.clone(),
            0,
            0,
            record.usage_count.unwrap_or(0),
            Some(1_711_000_000),
            Some(1_711_000_000),
        )?;
        self.admin_global_model_items
            .write()
            .expect("admin global model repository lock")
            .push(stored);
        self.get_admin_global_model_by_id(&record.id).await
    }

    async fn update_admin_global_model(
        &self,
        record: &UpdateAdminGlobalModelRecord,
    ) -> Result<Option<StoredAdminGlobalModel>, DataLayerError> {
        {
            let mut items = self
                .admin_global_model_items
                .write()
                .expect("admin global model repository lock");
            let Some(existing) = items.iter_mut().find(|item| item.id == record.id) else {
                return Ok(None);
            };
            existing.display_name = record.display_name.clone();
            existing.is_active = record.is_active;
            existing.default_price_per_request = record.default_price_per_request;
            existing.default_tiered_pricing = record.default_tiered_pricing.clone();
            existing.supported_capabilities = record.supported_capabilities.clone();
            existing.config = record.config.clone();
            if let Some(usage_count) = record.usage_count {
                existing.usage_count = usage_count;
            }
            existing.updated_at_unix_secs = Some(1_711_000_100);
        }
        self.get_admin_global_model_by_id(&record.id).await
    }

    async fn delete_admin_global_models(
        &self,
        global_model_ids: &[String],
    ) -> Result<Vec<String>, DataLayerError> {
        use std::collections::BTreeSet;
        let requested = global_model_ids.iter().collect::<BTreeSet<_>>();
        let mut globals = self
            .admin_global_model_items
            .write()
            .expect("admin global model repository lock");
        let mut deleted = BTreeSet::new();
        globals.retain(|item| {
            if requested.contains(&item.id) {
                deleted.insert(item.id.clone());
                false
            } else {
                true
            }
        });
        self.admin_provider_model_items
            .write()
            .expect("admin provider model repository lock")
            .retain(|item| !deleted.contains(&item.global_model_id));
        Ok(deleted.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::InMemoryGlobalModelReadRepository;
    use crate::repository::global_models::{
        CreateAdminGlobalModelRecord, GlobalModelReadRepository, GlobalModelWriteRepository,
        PublicCatalogModelListQuery, PublicCatalogModelSearchQuery, PublicGlobalModelQuery,
        StoredPublicCatalogModel, StoredPublicGlobalModel,
    };

    fn sample_model(
        id: &str,
        name: &str,
        display_name: &str,
        is_active: bool,
    ) -> StoredPublicGlobalModel {
        StoredPublicGlobalModel::new(
            id.to_string(),
            name.to_string(),
            Some(display_name.to_string()),
            is_active,
            Some(0.02),
            Some(json!({"tiers":[{"up_to": null, "input_price_per_1m": 3.0, "output_price_per_1m": 15.0}]})),
            Some(json!(["vision"])),
            Some(json!({"family": "test"})),
            0,
        )
        .expect("global model should build")
    }

    fn sample_public_catalog_model(
        id: &str,
        provider_id: &str,
        provider_name: &str,
        provider_model_name: &str,
        name: &str,
        display_name: &str,
    ) -> StoredPublicCatalogModel {
        StoredPublicCatalogModel::new(
            id.to_string(),
            provider_id.to_string(),
            provider_name.to_string(),
            provider_model_name.to_string(),
            name.to_string(),
            display_name.to_string(),
            Some(format!("{display_name} description")),
            Some(format!("https://cdn.example/{name}.png")),
            Some(3.0),
            Some(15.0),
            Some(1.5),
            Some(0.3),
            Some(true),
            Some(true),
            Some(true),
            Some(false),
            true,
        )
        .expect("public catalog model should build")
    }

    #[tokio::test]
    async fn model_import_reuses_rows_and_scopes_aliases_to_the_provider() {
        use aether_data_contracts::repository::global_models::{
            AdminGlobalModelListQuery, AdminModelImport, AdminModelImportIds,
        };
        let repo = InMemoryGlobalModelReadRepository::default();
        let request = |provider: &str, suffix: &str| AdminModelImport {
            provider_id: provider.into(),
            candidates: ["beta", "alpha"]
                .map(|name| {
                    (
                        name.to_owned(),
                        AdminModelImportIds {
                            global_model_id: format!("global-{name}-{suffix}"),
                            provider_model_id: format!("link-{name}-{suffix}"),
                        },
                    )
                })
                .into_iter()
                .collect(),
            price_per_request: Some(0.25),
            tiered_pricing: None,
            default_tiered_pricing: json!({"tiers":[]}),
        };
        let first = repo
            .import_admin_models(&request("one", "1"))
            .await
            .unwrap();
        let repeat = repo
            .import_admin_models(&request("one", "2"))
            .await
            .unwrap();
        let other = repo
            .import_admin_models(&request("two", "3"))
            .await
            .unwrap();
        assert!(first
            .values()
            .all(|row| row.created_global_model && row.created_provider_model));
        assert!(repeat
            .values()
            .all(|row| !row.created_global_model && !row.created_provider_model));
        assert!(other
            .values()
            .all(|row| !row.created_global_model && row.created_provider_model));
        assert_eq!(
            repeat["alpha"].provider_model_id,
            first["alpha"].provider_model_id
        );
        assert_eq!(other["beta"].global_model_id, first["beta"].global_model_id);
        let ids = repo
            .provider_model_ids_by_name("two", &["alpha".into(), "missing".into()])
            .await
            .unwrap();
        assert_eq!(ids.len(), 1);
        assert_eq!(ids["alpha"], "link-alpha-3");
        let page = repo
            .list_admin_global_model_options(&AdminGlobalModelListQuery {
                offset: 1,
                limit: 1,
                search: Some(" A ".into()),
                is_active: Some(true),
            })
            .await
            .unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.items[0].id, "global-beta-1");
        let mut bad = request("bad", "4");
        bad.price_per_request = Some(-1.0);
        assert!(repo.import_admin_models(&bad).await.is_err());
        assert!(repo
            .provider_model_ids_by_name("bad", &["alpha".into()])
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn embedding_model_metadata_roundtrip() {
        let repository =
            InMemoryGlobalModelReadRepository::seed(Vec::<StoredPublicGlobalModel>::new());
        let record = CreateAdminGlobalModelRecord::new(
            "gm-embedding".to_string(),
            "text-embedding-3-small".to_string(),
            "Text Embedding 3 Small".to_string(),
            true,
            None,
            Some(json!({"tiers":[{"up_to":null,"input_price_per_1m":0.02}]})),
            Some(json!(["embedding"])),
            Some(json!({
                "api_formats": ["openai:embedding"],
                "dimensions": 1536
            })),
        )
        .expect("embedding global model should validate");

        repository
            .create_admin_global_model(&record)
            .await
            .expect("embedding global model should persist")
            .expect("embedding global model should be returned");

        let stored = repository
            .get_admin_global_model_by_name("text-embedding-3-small")
            .await
            .expect("embedding global model should read")
            .expect("embedding global model should exist");

        assert_eq!(stored.supported_capabilities, Some(json!(["embedding"])));
        assert_eq!(
            stored
                .config
                .as_ref()
                .and_then(|value| value.get("dimensions")),
            Some(&json!(1536))
        );
        assert_eq!(
            stored
                .default_tiered_pricing
                .as_ref()
                .and_then(|value| value.get("tiers"))
                .and_then(serde_json::Value::as_array)
                .and_then(|tiers| tiers.first())
                .and_then(|tier| tier.get("input_price_per_1m"))
                .and_then(serde_json::Value::as_f64),
            Some(0.02)
        );
    }

    #[tokio::test]
    async fn embedding_missing_billing_config_rejected() {
        let error = CreateAdminGlobalModelRecord::new(
            "gm-embedding".to_string(),
            "text-embedding-3-small".to_string(),
            "Text Embedding 3 Small".to_string(),
            true,
            None,
            None,
            Some(json!(["embedding"])),
            None,
        )
        .expect_err("embedding metadata without billing should fail closed");

        assert!(error
            .to_string()
            .contains("embedding global model requires"));
    }

    #[tokio::test]
    async fn defaults_to_active_models_only() {
        let repository = InMemoryGlobalModelReadRepository::seed(vec![
            sample_model("gm-1", "claude-sonnet-4-5", "Claude Sonnet 4.5", true),
            sample_model("gm-2", "legacy-model", "Legacy Model", false),
        ]);

        let page = repository
            .list_public_models(&PublicGlobalModelQuery {
                offset: 0,
                limit: 50,
                is_active: None,
                search: None,
            })
            .await
            .expect("list should succeed");

        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].name, "claude-sonnet-4-5");
    }

    #[tokio::test]
    async fn search_matches_name_and_display_name() {
        let repository = InMemoryGlobalModelReadRepository::seed(vec![
            sample_model("gm-1", "gpt-5", "GPT 5", true),
            sample_model("gm-2", "claude-sonnet-4-5", "Claude Sonnet 4.5", true),
        ]);

        let page = repository
            .list_public_models(&PublicGlobalModelQuery {
                offset: 0,
                limit: 50,
                is_active: None,
                search: Some("sonnet".to_string()),
            })
            .await
            .expect("list should succeed");

        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].name, "claude-sonnet-4-5");
    }

    #[tokio::test]
    async fn get_public_model_by_name_only_returns_active_exact_match() {
        let repository = InMemoryGlobalModelReadRepository::seed(vec![
            sample_model("gm-1", "gpt-5", "GPT 5", true),
            sample_model("gm-2", "gpt-5-old", "GPT 5 Old", false),
        ]);

        let model = repository
            .get_public_model_by_name("gpt-5")
            .await
            .expect("lookup should succeed");
        assert_eq!(model.expect("model should exist").name, "gpt-5");

        let missing = repository
            .get_public_model_by_name("gpt-5-old")
            .await
            .expect("lookup should succeed");
        assert!(missing.is_none());
    }

    #[tokio::test]
    async fn lists_public_catalog_models_with_provider_filter() {
        let repository =
            InMemoryGlobalModelReadRepository::seed(Vec::<StoredPublicGlobalModel>::new())
                .with_public_catalog_models(vec![
                    sample_public_catalog_model(
                        "model-1",
                        "provider-openai",
                        "openai",
                        "gpt-5-preview",
                        "gpt-5",
                        "GPT 5",
                    ),
                    sample_public_catalog_model(
                        "model-2",
                        "provider-claude",
                        "claude",
                        "claude-3-7-sonnet",
                        "claude-3-7-sonnet",
                        "Claude 3.7 Sonnet",
                    ),
                ]);

        let items = repository
            .list_public_catalog_models(&PublicCatalogModelListQuery {
                provider_id: Some("provider-openai".to_string()),
                offset: 0,
                limit: 50,
            })
            .await
            .expect("list should succeed");

        assert_eq!(items.len(), 1);
        assert_eq!(items[0].provider_id, "provider-openai");
        assert_eq!(items[0].name, "gpt-5");
    }

    #[tokio::test]
    async fn public_catalog_preserves_embedding_capability_without_contaminating_chat_models() {
        let mut embedding_model = sample_public_catalog_model(
            "model-embedding",
            "provider-openai",
            "openai",
            "text-embedding-3-small",
            "text-embedding-3-small",
            "Text Embedding 3 Small",
        );
        embedding_model.supports_embedding = Some(true);
        embedding_model.supports_streaming = Some(false);
        let chat_model = sample_public_catalog_model(
            "model-chat",
            "provider-openai",
            "openai",
            "gpt-5-upstream",
            "gpt-5",
            "GPT 5",
        );
        let repository =
            InMemoryGlobalModelReadRepository::seed(Vec::<StoredPublicGlobalModel>::new())
                .with_public_catalog_models(vec![embedding_model, chat_model]);

        let items = repository
            .list_public_catalog_models(&PublicCatalogModelListQuery {
                provider_id: Some("provider-openai".to_string()),
                offset: 0,
                limit: 50,
            })
            .await
            .expect("catalog should list");

        let embedding = items
            .iter()
            .find(|item| item.name == "text-embedding-3-small")
            .expect("embedding model should be listed");
        let chat = items
            .iter()
            .find(|item| item.name == "gpt-5")
            .expect("chat model should be listed");
        assert_eq!(embedding.supports_embedding, Some(true));
        assert_eq!(embedding.supports_streaming, Some(false));
        assert_eq!(chat.supports_embedding, Some(false));
    }

    #[tokio::test]
    async fn searches_public_catalog_models_by_provider_and_display_name() {
        let repository =
            InMemoryGlobalModelReadRepository::seed(Vec::<StoredPublicGlobalModel>::new())
                .with_public_catalog_models(vec![
                    sample_public_catalog_model(
                        "model-1",
                        "provider-openai",
                        "openai",
                        "gpt-5-preview",
                        "gpt-5",
                        "GPT 5",
                    ),
                    sample_public_catalog_model(
                        "model-2",
                        "provider-claude",
                        "claude",
                        "claude-3-7-sonnet",
                        "claude-3-7-sonnet",
                        "Claude 3.7 Sonnet",
                    ),
                ]);

        let items = repository
            .search_public_catalog_models(&PublicCatalogModelSearchQuery {
                search: "sonnet".to_string(),
                provider_id: Some("provider-claude".to_string()),
                limit: 20,
            })
            .await
            .expect("search should succeed");

        assert_eq!(items.len(), 1);
        assert_eq!(items[0].provider_name, "claude");
        assert_eq!(items[0].display_name, "Claude 3.7 Sonnet");
    }
}
