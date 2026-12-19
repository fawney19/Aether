use crate::api::admin_api;
use crate::api::control::GatewayPublicRequestContext;
use crate::identity::management_token_permissions::{
    audit_admin_read_only_management_token_permissions,
    validate_management_token_admin_route_permission,
};
use crate::observability::audit::attach_admin_audit_event;
use crate::{AppState, GatewayError};
use axum::body::{Body, Bytes};
use axum::http::{self, Response};
use axum::response::IntoResponse;
use serde_json::json;
use tracing::warn;

pub(super) async fn maybe_build_local_console_response(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    remote_addr: &std::net::SocketAddr,
    request_headers: &http::HeaderMap,
    client_ip: std::net::IpAddr,
    request_body: Option<&Bytes>,
) -> Result<Option<Response<Body>>, GatewayError> {
    use crate::api::handlers::{public, shared};

    let decision = request_context.control_decision.as_ref();
    let response = match decision.and_then(|d| d.route_class.as_deref()) {
        Some("admin_proxy") => {
            if decision.and_then(|d| d.admin_principal.as_ref()).is_none() {
                shared::build_admin_proxy_auth_required_response(request_context)
            } else if let Some(denied) =
                maybe_build_management_token_permission_denied_response(request_context)
            {
                denied
            } else {
                match admin_api::maybe_build_local_admin_response(
                    admin_api::AdminRouteRequest::new(
                        state,
                        request_context,
                        remote_addr,
                        request_headers,
                        request_body,
                    ),
                )
                .await
                {
                    Ok(Some(response)) => response,
                    Ok(None) => shared::build_unhandled_admin_proxy_response(request_context),
                    Err(error) => error.into_response(),
                }
            }
        }
        // Never fall through to another handler for an unmatched admin URL.
        _ if request_context.request_path.starts_with("/api/admin/") => {
            shared::build_unhandled_admin_proxy_response(request_context)
        }
        Some("public_support") => public::maybe_build_local_public_support_response(
            state,
            request_context,
            request_headers,
            remote_addr,
            client_ip,
            request_body,
        )
        .await
        .unwrap_or_else(|| public::build_unhandled_public_support_response(request_context)),
        _ => return Ok(None),
    };
    if request_context.request_path.starts_with("/api/")
        && decision.and_then(|d| d.route_family.as_deref()) != Some("payment_callback")
        && decision.and_then(|d| d.route_kind.as_deref()) != Some("callback")
    {
        if let Some(route) = decision {
            if !matches!(
                response.status(),
                http::StatusCode::UNAUTHORIZED | http::StatusCode::FORBIDDEN
            ) {
                state.console_compatibility.record(route);
            }
        }
        shared::console::normalize_error(response).await.map(Some)
    } else {
        Ok(Some(response))
    }
}

fn maybe_build_management_token_permission_denied_response(
    request_context: &GatewayPublicRequestContext,
) -> Option<Response<Body>> {
    let decision = request_context.control_decision.as_ref()?;
    let admin_principal = decision.admin_principal.as_ref()?;
    let audit_admin_read_only_permissions;
    let token_permissions =
        if crate::identity::roles::can_write_admin_console(&admin_principal.user_role) {
            admin_principal.management_token_permissions.as_deref()
        } else {
            audit_admin_read_only_permissions =
                audit_admin_read_only_management_token_permissions();
            Some(audit_admin_read_only_permissions.as_slice())
        };
    let denied = validate_management_token_admin_route_permission(
        &request_context.request_method,
        decision,
        token_permissions,
    )
    .err()?;
    let actor_id = admin_principal
        .management_token_id
        .as_deref()
        .unwrap_or(admin_principal.user_id.as_str());

    warn!(
        trace_id = %request_context.trace_id,
        admin_actor_id = %actor_id,
        admin_user_role = %admin_principal.user_role,
        route_family = decision.route_family.as_deref().unwrap_or("unknown"),
        route_kind = decision.route_kind.as_deref().unwrap_or("unknown"),
        required_permission = %denied.required_permission,
        "admin route permission denied"
    );

    let mut response = crate::api::handlers::shared::console::json_response(
        http::StatusCode::FORBIDDEN,
        json!({
            "detail": "management token permission denied",
            "required_permission": denied.required_permission,
            "route_family": decision.route_family.as_deref(),
            "route_kind": decision.route_kind.as_deref(),
            "request_path": request_context.request_path,
        }),
    );
    attach_admin_audit_event(
        &mut response,
        "admin_route_permission_denied",
        "permission_denied",
        "admin_route_permission",
        actor_id,
    );
    Some(response)
}
