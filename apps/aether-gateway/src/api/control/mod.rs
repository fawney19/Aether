#[cfg(test)]
use axum::http::Uri;

mod execute;
mod public;
mod route;

pub(crate) use execute::{allows_control_execute_emergency, maybe_execute_via_control};
pub(crate) use public::{
    resolve_public_request_context, resolve_public_request_context_with_trusted_auth,
    resolve_public_request_context_without_trusted_auth, GatewayPublicRequestContext,
};
#[cfg(test)]
pub(crate) use route::classify_control_route;
pub(crate) use route::{resolve_control_route, GatewayControlDecision};

#[cfg(test)]
mod tests;
