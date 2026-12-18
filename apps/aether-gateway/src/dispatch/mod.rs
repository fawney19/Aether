//! Route selection, sticky sessions, account scheduling, and candidate persistence.
pub(crate) mod candidates;
pub(crate) mod client_session_affinity;
pub(crate) mod provider_pool_demand;
pub(crate) mod routing;
pub(crate) mod scheduler;

pub(crate) mod pool_scheduler;
pub(crate) mod refs;
