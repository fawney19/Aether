mod memory;

#[cfg(feature = "postgres")]
pub use aether_data_adapters_postgres::SqlxProviderQuotaRepository;
#[allow(unused_imports)]
pub(crate) use aether_data_contracts::repository::quota::{
    ProviderQuotaReadRepository, ProviderQuotaRepository, ProviderQuotaWriteRepository,
    StoredProviderQuotaSnapshot,
};
pub use memory::InMemoryProviderQuotaRepository;
