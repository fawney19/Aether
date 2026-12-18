mod memory;

#[cfg(feature = "postgres")]
pub use aether_data_adapters_postgres::{SqlxAuthModuleReadRepository, SqlxAuthModuleRepository};
pub use aether_data_contracts::repository::auth_modules::{
    AuthModuleReadRepository, AuthModuleWriteRepository, CompareAndSwapLdapConfigResult,
    LdapBindPasswordUpdate, StoredLdapModuleConfig, StoredOAuthProviderModuleConfig,
};
pub use memory::InMemoryAuthModuleReadRepository;
