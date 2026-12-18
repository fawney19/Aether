//! Compatibility paths for database adapter crates.
//!
//! Adapter code belongs in `aether-data-adapters-postgres`. These modules preserve existing `aether_data_runtime::driver`
//! imports while application-facing composition remains in `backend`.

#[cfg(feature = "postgres")]
pub mod postgres;
