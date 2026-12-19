//! Resolve principals and permissions before admission checks.
pub(crate) use aether_identity::{ip_rules, roles};

pub(crate) mod internal_gateway_auth;
pub(crate) mod local_auth_token;
pub(crate) mod management_token_auth;
pub(crate) mod management_token_permissions;

mod credentials;
mod gate;
mod principal;
mod resolution;
pub(crate) mod session;
mod types;

pub(crate) use credentials::extract_requested_model;
pub(crate) use credentials::resolve_gateway_credential_carrier;
pub(crate) use gate::{
    request_model_local_rejection, should_buffer_request_for_local_auth,
    trusted_auth_local_rejection, GatewayLocalAuthRejection,
};
pub(crate) use resolution::{
    refresh_execution_runtime_auth_context, refresh_execution_runtime_auth_context_with_snapshot,
    resolve_execution_runtime_auth_context, resolve_local_admin_session_principal,
    GatewayAdminPrincipalContext, GatewayControlAuthContext,
};
pub(crate) use resolution::{
    resolve_control_decision_auth_with_trusted_auth, ControlDecisionAuthResolution,
};
pub(crate) use types::GatewayCredentialCarrier;
