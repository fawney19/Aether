//! Shared, deterministic pricing and settlement amounts. No I/O or live configuration.
mod catalog;
mod customer;

pub use aether_money::{quantize_money, Usd};
pub use catalog::{explicit_pricing_catalog_state, ExplicitPricingCatalogState};
pub use customer::{BillingMultiplierSnapshot, CustomerPricing, PricingError};
