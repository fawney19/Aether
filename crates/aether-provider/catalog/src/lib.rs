//! Provider domain contracts independent from transport and persistence.

use aether_data_types::DataLayerError;
pub mod repository;

mod capability;
mod catalog;
mod health;
mod mapping;
pub mod plugin;
mod policy;

pub use capability::ProviderCapability;
pub use catalog::{ProviderConfigError, ProviderDescriptor};
pub use health::ProviderHealth;
pub use mapping::matches_model_mapping;
pub use policy::ProviderEligibilityPolicy;
