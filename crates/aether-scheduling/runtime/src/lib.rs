//! Shared runtime operations for account pools. The scheduler reads only a candidate page;
//! management may explicitly request a full snapshot.
mod config;
pub mod demand;
mod policy;
pub mod state;
mod types;

pub use self::config::{
    pool_probe_max_keys_per_provider, provider_pool_cache_affinity_enabled, provider_pool_config,
    provider_pool_config_from_config_value,
};
pub use self::types::{
    provider_pool_quota_probe_active_members_key, ProviderPoolConfig, ProviderPoolRuntimeState,
    ProviderPoolSchedulingPreset, ProviderPoolUnschedulableRule, PROVIDER_POOL_SCAN_BATCH,
};
