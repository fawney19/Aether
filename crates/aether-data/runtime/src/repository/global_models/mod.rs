mod memory;

#[cfg(feature = "postgres")]
pub use aether_data_adapters_postgres::SqlxGlobalModelReadRepository;
#[allow(unused_imports)]
pub(crate) use aether_data_contracts::repository::global_models::{
    metadata_supports_embedding, AdminGlobalModelListQuery, AdminModelAssignment,
    AdminProviderModelListQuery, CreateAdminGlobalModelRecord, GlobalModelReadRepository,
    GlobalModelSnapshot, GlobalModelWriteRepository, ModelAssignmentOutcome,
    PublicCatalogModelListQuery, PublicCatalogModelSearchQuery, PublicGlobalModelQuery,
    StoredAdminGlobalModel, StoredAdminGlobalModelPage, StoredAdminProviderModel,
    StoredProviderActiveGlobalModel, StoredProviderModelStats, StoredPublicCatalogModel,
    StoredPublicGlobalModel, StoredPublicGlobalModelPage, UpdateAdminGlobalModelRecord,
    UpsertAdminProviderModelRecord,
};
pub use memory::InMemoryGlobalModelReadRepository;
