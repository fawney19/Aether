//! Common checks for local, signed console tokens. Credential extraction, refresh
//! rotation and HTTP errors belong to their respective callers.
use super::{local_auth_token::local_auth_token_identity_matches_user, roles};
use crate::api::headers::header_value_str;
use crate::{AppState, GatewayError, GatewayUserSessionView};
use aether_data_runtime::repository::users::StoredUserAuthRecord;
use chrono::{DateTime, Utc};
use http::HeaderMap;
use serde_json::{Map, Value};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionUse {
    Account,
    Admin,
    Logout,
    RefreshCookie,
}

#[derive(Debug)]
pub(crate) enum SessionError {
    InvalidUserId,
    MissingSessionId,
    UnknownUser,
    Disabled,
    Deleted,
    NotAdmin,
    IdentityMismatch,
    InvalidDevice,
    InvalidSession,
    DeviceMismatch,
    SessionLookup(GatewayError),
}

pub(crate) struct ValidatedSession {
    pub(crate) user: StoredUserAuthRecord,
    pub(crate) session: GatewayUserSessionView,
    pub(crate) now: DateTime<Utc>,
}

pub(crate) fn client_device_id(headers: &HeaderMap, query: Option<&str>) -> Option<String> {
    let candidate = header_value_str(headers, "x-client-device-id").or_else(|| {
        url::form_urlencoded::parse(query?.as_bytes())
            .find(|(key, _)| key == "client_device_id")
            .map(|(_, value)| value.into_owned())
    })?;
    let candidate = candidate.trim();
    if candidate.is_empty()
        || candidate.len() > 128
        || !candidate
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return None;
    }
    Some(candidate.to_owned())
}

pub(crate) fn auth_user_agent(headers: &HeaderMap) -> Option<String> {
    header_value_str(headers, http::header::USER_AGENT.as_str())
        .map(|value| value.chars().take(1000).collect())
}

pub(crate) fn check_binding(
    session: &GatewayUserSessionView,
    security_version: i64,
    device: &str,
    now: DateTime<Utc>,
) -> Result<(), SessionError> {
    if session.is_revoked()
        || session.is_expired(now)
        || session.security_version != security_version
    {
        return Err(SessionError::InvalidSession);
    }
    if session.client_device_id != device {
        return Err(SessionError::DeviceMismatch);
    }
    Ok(())
}

pub(crate) async fn resolve_session(
    state: &AppState,
    claims: &Map<String, Value>,
    headers: &HeaderMap,
    query: Option<&str>,
    purpose: SessionUse,
) -> Result<ValidatedSession, SessionError> {
    use SessionError::*;
    let user_id = claims
        .get("user_id")
        .and_then(Value::as_str)
        .ok_or(InvalidUserId)?;
    let session_id = claims
        .get("session_id")
        .and_then(Value::as_str)
        .ok_or(MissingSessionId)?;
    // Cookie-authenticated requests require a non-simple header. Bearer clients
    // also support a query parameter for streams that cannot set custom headers.
    let device = client_device_id(
        headers,
        if purpose == SessionUse::RefreshCookie {
            None
        } else {
            query
        },
    );
    if purpose == SessionUse::Admin && device.is_none() {
        return Err(InvalidDevice);
    }
    let (user, session) = state
        .find_user_auth_session(user_id, session_id)
        .await
        .map_err(SessionLookup)?
        .ok_or(UnknownUser)?;
    if !user.is_active {
        return Err(Disabled);
    }
    if user.is_deleted {
        return Err(Deleted);
    }
    if purpose == SessionUse::Admin && !roles::can_access_admin_console(&user.role) {
        return Err(NotAdmin);
    }
    if !local_auth_token_identity_matches_user(claims, &user) {
        return Err(IdentityMismatch);
    }
    let device = device.ok_or(InvalidDevice)?;
    let session = session.ok_or(InvalidSession)?;
    let now = Utc::now();
    check_binding(&session, user.security_version, &device, now)?;
    if matches!(purpose, SessionUse::Account | SessionUse::Admin) && session.should_touch(now) {
        let _ = state
            .touch_user_session(
                user_id,
                session_id,
                now,
                None,
                auth_user_agent(headers).as_deref(),
            )
            .await;
    }
    Ok(ValidatedSession { user, session, now })
}

#[cfg(test)]
mod tests;
