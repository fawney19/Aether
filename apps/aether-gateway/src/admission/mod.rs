//! Request-specific spending checks. Auth owns the identity and permissions.
//! Plan admission holds only short-lived limits. Settlement remains asynchronous.
mod capacity;
pub(crate) mod plan;
mod pricing;
pub(crate) mod rate_limit;
#[cfg(test)]
mod tests;
pub(crate) mod upstream;
pub(crate) use capacity::{execution_plan_balance_capacity_rejection, AttemptPricing};
