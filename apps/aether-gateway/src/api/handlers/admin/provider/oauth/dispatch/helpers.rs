use crate::api::handlers::admin::shared::attach_admin_audit_response;
use axum::{
    body::Body,
    response::{IntoResponse, Response},
};
use serde_json::{Map, Value};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn admin_provider_oauth_single_import_audit_taxonomy(
    request_body: Option<&axum::body::Bytes>,
) -> (&'static str, &'static str) {
    let creates_agent_identity = request_body
        .and_then(|body| serde_json::from_slice::<Value>(body).ok())
        .and_then(|value| value.as_object().cloned())
        .is_some_and(|payload| {
            payload
                .get("create_agent_identity")
                .and_then(Value::as_bool)
                == Some(true)
        });
    if creates_agent_identity {
        (
            "admin_provider_oauth_agent_identity_created",
            "create_provider_agent_identity",
        )
    } else {
        (
            "admin_provider_oauth_refresh_token_imported",
            "import_provider_oauth_refresh_token",
        )
    }
}

pub(super) fn attach_admin_provider_oauth_audit_response(
    response: Response<Body>,
    event_name: &'static str,
    action: &'static str,
    target_type: &'static str,
    target_id: Option<String>,
) -> Response<Body> {
    if !response.status().is_success() {
        return response;
    }
    let Some(target_id) = target_id else {
        return response;
    };
    attach_admin_audit_response(response, event_name, action, target_type, &target_id)
}

pub(super) fn admin_provider_oauth_key_name_from_auth_config(
    provider_type: &str,
    auth_config: &Map<String, Value>,
    batch_index: Option<usize>,
) -> String {
    if let Some(email) = trimmed_auth_config_string(auth_config, "email") {
        return email;
    }
    if provider_type.trim().eq_ignore_ascii_case("grok") {
        if let Some(user_id) = trimmed_auth_config_string(auth_config, "user_id") {
            return user_id;
        }
    }

    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    match batch_index {
        Some(index) => format!("账号_{timestamp}_{index}"),
        None => format!("账号_{timestamp}"),
    }
}

fn trimmed_auth_config_string(auth_config: &Map<String, Value>, key: &str) -> Option<String> {
    auth_config
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests;
