//! HTTP routing, ingress policy, and request handlers.
pub(crate) mod admin_api;
pub(crate) mod constants;
pub(crate) mod control;
pub(crate) mod frontdoor_loop_guard;
pub(crate) mod handlers;
pub(crate) mod headers;
pub(crate) mod middleware;
pub(crate) mod router;

pub(crate) mod ai;
pub(crate) mod backend;
mod ops;
pub(crate) mod response;
mod status;

pub(crate) use ai::mount_ai_routes;
pub(crate) use backend::{
    mount_admin_routes, mount_internal_routes, mount_oauth_routes, mount_public_support_routes,
};
pub(crate) use ops::mount_operational_routes;
pub(crate) use status::mount_status_routes;
