mod memory;

#[cfg(feature = "postgres")]
pub use aether_data_adapters_postgres::SqlxMinimalCandidateSelectionReadRepository;
#[allow(unused_imports)]
pub(crate) use aether_data_contracts::repository::candidate_selection::{
    MinimalCandidateSelectionReadRepository, MinimalCandidateSelectionRepository,
    StoredApiFormatCandidateRowsQuery, StoredMinimalCandidateSelectionRow,
    StoredPoolKeyCandidateOrder, StoredPoolKeyCandidateRowsByKeyIdsQuery,
    StoredPoolKeyCandidateRowsQuery, StoredProviderModelMapping,
    StoredRequestedModelCandidateRowsQuery,
};
pub use memory::InMemoryMinimalCandidateSelectionReadRepository;
