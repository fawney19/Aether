use super::{
    auth_access_token_expiry_hours, auth_now, auth_refresh_cookie_name, auth_user_agent,
    build_auth_error_response, build_auth_internal_error_response, build_auth_json_response,
    build_auth_refresh_cookie_clear_header, build_auth_refresh_cookie_header, extract_bearer_token,
    extract_cookie_value, http, invalid_device_response, json, AppState, Body,
    GatewayPublicRequestContext, Response, AUTH_REFRESH_TOKEN_EXPIRATION_DAYS,
};
use crate::api::handlers::public::build_public_user_modules_status_payload;
use crate::api::handlers::public::support::mark_sensitive_response_no_store;
use crate::api::handlers::shared::query_param_optional_bool;
use crate::identity::local_auth_token::LocalAuthTokenType;
use crate::GatewayUserSessionView;
use uuid::Uuid;

fn auth_token_error_is_internal(detail: &str) -> bool {
    !matches!(detail, "无效的Token" | "Token已过期") && !detail.starts_with("Token类型错误:")
}

pub(crate) use crate::identity::local_auth_token::{
    create_local_auth_token as create_auth_token, decode_local_auth_token as decode_auth_token,
};
use crate::identity::session::{resolve_session, SessionError, SessionUse, ValidatedSession};

pub(crate) fn build_auth_wallet_summary_payload(
    wallet: Option<&aether_data_runtime::repository::wallet::StoredWalletSnapshot>,
) -> serde_json::Value {
    let recharge_balance = wallet.map(|value| value.balance).unwrap_or(0.0);
    let gift_balance = wallet.map(|value| value.gift_balance).unwrap_or(0.0);
    let limit_mode = wallet
        .map(|value| value.limit_mode.clone())
        .unwrap_or_else(|| "finite".to_string());
    json!({
        "id": wallet.map(|value| value.id.clone()),
        "balance": recharge_balance + gift_balance,
        "recharge_balance": recharge_balance,
        "gift_balance": gift_balance,
        "refundable_balance": recharge_balance,
        "currency": wallet.map(|value| value.currency.clone()).unwrap_or_else(|| "USD".to_string()),
        "status": wallet.map(|value| value.status.clone()).unwrap_or_else(|| "active".to_string()),
        "limit_mode": limit_mode,
        "unlimited": wallet
            .map(|value| value.limit_mode.eq_ignore_ascii_case("unlimited"))
            .unwrap_or(false),
        "total_recharged": wallet.map(|value| value.total_recharged).unwrap_or(0.0),
        "total_consumed": wallet.map(|value| value.total_consumed).unwrap_or(0.0),
        "total_refunded": wallet.map(|value| value.total_refunded).unwrap_or(0.0),
        "total_adjusted": wallet.map(|value| value.total_adjusted).unwrap_or(0.0),
        "updated_at": wallet
            .and_then(|value| {
                chrono::DateTime::<chrono::Utc>::from_timestamp(value.updated_at_unix_secs as i64, 0)
            })
            .map(|value| value.to_rfc3339()),
    })
}

fn build_auth_me_payload(
    user: &aether_data_runtime::repository::users::StoredUserAuthRecord,
    wallet: Option<&aether_data_runtime::repository::wallet::StoredWalletSnapshot>,
    feature_settings: Option<serde_json::Value>,
) -> serde_json::Value {
    let billing = build_auth_wallet_summary_payload(wallet);
    let has_password = user
        .password_hash
        .as_deref()
        .is_some_and(|value| !value.is_empty());
    json!({
        "id": user.id,
        "email": user.email,
        "username": user.username,
        "role": user.role,
        "is_active": user.is_active,
        "billing": billing,
        "allowed_providers": user.allowed_providers,
        "allowed_api_formats": user.allowed_api_formats,
        "allowed_models": user.allowed_models,
        "created_at": user.created_at.map(|value| value.to_rfc3339()),
        "last_login_at": user.last_login_at.map(|value| value.to_rfc3339()),
        "auth_source": user.auth_source,
        "has_password": has_password,
        "feature_settings": feature_settings,
    })
}

#[derive(Debug, Clone)]
pub(crate) struct AuthenticatedLocalUserContext {
    pub(crate) user: aether_data_runtime::repository::users::StoredUserAuthRecord,
    pub(crate) session_id: String,
}

pub(crate) async fn resolve_authenticated_local_user(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    headers: &http::HeaderMap,
) -> Result<AuthenticatedLocalUserContext, Response<Body>> {
    let Some(token) = extract_bearer_token(headers) else {
        return Err(build_auth_error_response(
            http::StatusCode::UNAUTHORIZED,
            "缺少用户凭证",
            false,
        ));
    };
    let claims = match decode_auth_token(&token, LocalAuthTokenType::Access) {
        Ok(value) => value,
        Err(detail) => {
            if auth_token_error_is_internal(&detail) {
                return Err(build_auth_internal_error_response(
                    "auth_access_token_decode_failed",
                    detail,
                    false,
                ));
            }
            return Err(build_auth_error_response(
                http::StatusCode::UNAUTHORIZED,
                "无效的用户令牌",
                false,
            ));
        }
    };
    let validated = resolve_session(
        state,
        &claims,
        headers,
        request_context.request_query_string.as_deref(),
        SessionUse::Account,
    )
    .await
    .map_err(|err| session_error_response(err, false))?;
    Ok(AuthenticatedLocalUserContext {
        user: validated.user,
        session_id: validated.session.id,
    })
}

fn session_error_response(error: SessionError, refresh: bool) -> Response<Body> {
    use http::StatusCode;
    use SessionError::*;
    let (status, detail) = match error {
        SessionLookup(err) => {
            return build_auth_internal_error_response(
                if refresh {
                    "auth_refresh_session_lookup_failed"
                } else {
                    "auth_session_lookup_failed"
                },
                err,
                refresh,
            )
        }
        InvalidDevice => return invalid_device_response(),
        InvalidUserId | MissingSessionId | UnknownUser | IdentityMismatch if refresh => {
            (StatusCode::UNAUTHORIZED, "无效的刷新令牌")
        }
        InvalidUserId => (StatusCode::UNAUTHORIZED, "无效的用户令牌"),
        IdentityMismatch | NotAdmin => (StatusCode::FORBIDDEN, "无效的用户令牌"),
        Disabled if refresh => (StatusCode::FORBIDDEN, "用户已禁用"),
        Disabled | Deleted | UnknownUser => (StatusCode::FORBIDDEN, "用户不存在或已禁用"),
        MissingSessionId | InvalidSession => {
            (StatusCode::UNAUTHORIZED, "登录会话已失效，请重新登录")
        }
        DeviceMismatch => (StatusCode::UNAUTHORIZED, "设备标识与登录会话不匹配"),
    };
    build_auth_error_response(status, detail, refresh)
}

pub(crate) async fn handle_auth_me(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    headers: &http::HeaderMap,
) -> Response<Body> {
    let auth = match resolve_authenticated_local_user(state, request_context, headers).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    let include_modules = query_param_optional_bool(
        request_context.request_query_string.as_deref(),
        "include_modules",
    ) == Some(true);
    let (wallet, feature_settings, modules) = tokio::join!(
        state.read_wallet_snapshot_for_auth(&auth.user.id, "", false),
        state.read_user_feature_settings(&auth.user.id),
        async {
            if !include_modules {
                return None;
            }
            // Module availability must not prevent the user from signing in.
            // Omit the field on error so the client can retry independently.
            match build_public_user_modules_status_payload(state).await {
                Ok(status) => Some(status),
                Err(err) => {
                    tracing::warn!(error = ?err, "failed to read user module status");
                    None
                }
            }
        },
    );
    let wallet = wallet.ok().flatten();
    let feature_settings = match feature_settings {
        Ok(value) => value,
        Err(err) => {
            return build_auth_internal_error_response(
                "auth_user_feature_settings_lookup_failed",
                err,
                false,
            )
        }
    };
    let mut payload = build_auth_me_payload(&auth.user, wallet.as_ref(), feature_settings);
    if include_modules {
        // The device proxy uses a deployment flag independently of the admin menu.
        payload["vscodex_enabled"] = json!(super::super::vscodex::vscodex_enabled());
        if crate::identity::roles::can_access_admin_console(&auth.user.role) {
            payload["provider_plugins_configured"] =
                json!(crate::providers::plugins::host_configured());
        }
    }
    if let Some(modules) = modules {
        payload["user_modules"] = modules;
    }
    mark_sensitive_response_no_store(build_auth_json_response(
        http::StatusCode::OK,
        payload,
        None,
    ))
}

pub(super) async fn handle_auth_refresh(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    headers: &http::HeaderMap,
) -> Response<Body> {
    if crate::api::headers::header_value_str(headers, http::header::CONTENT_LENGTH.as_str())
        .as_deref()
        .is_some_and(|value| value.trim() != "0")
    {
        return build_auth_error_response(
            http::StatusCode::BAD_REQUEST,
            "刷新接口不接受请求体，请使用 Cookie",
            true,
        );
    }
    let cookie_name = auth_refresh_cookie_name();
    let Some(refresh_token) = extract_cookie_value(headers, &cookie_name) else {
        return build_auth_error_response(http::StatusCode::UNAUTHORIZED, "缺少刷新令牌", true);
    };
    let claims = match decode_auth_token(&refresh_token, LocalAuthTokenType::Refresh) {
        Ok(value) => value,
        Err(detail) => {
            if auth_token_error_is_internal(&detail) {
                return build_auth_internal_error_response(
                    "auth_refresh_token_decode_failed",
                    detail,
                    true,
                );
            }
            return build_auth_error_response(http::StatusCode::UNAUTHORIZED, "刷新令牌失败", true);
        }
    };
    let ValidatedSession { user, session, now } =
        match resolve_session(state, &claims, headers, None, SessionUse::RefreshCookie).await {
            Ok(value) => value,
            Err(err) => return session_error_response(err, true),
        };
    let user_id = &user.id;
    let session_id = &session.id;
    let (is_valid, is_prev) = session.verify_refresh_token(&refresh_token, now);
    if !is_valid {
        match state
            .revoke_user_session(user_id, session_id, now, "refresh_token_reused")
            .await
        {
            Ok(true) => {}
            Ok(false) => {
                return build_auth_internal_error_response(
                    "auth_refresh_replay_revoke_failed",
                    "refresh-token replay session was not revoked",
                    true,
                )
            }
            Err(err) => {
                return build_auth_internal_error_response(
                    "auth_refresh_replay_revoke_failed",
                    err,
                    true,
                )
            }
        }
        return build_auth_error_response(
            http::StatusCode::UNAUTHORIZED,
            "登录会话已失效，请重新登录",
            true,
        );
    }
    if is_prev {
        return build_auth_error_response(
            http::StatusCode::CONFLICT,
            "刷新令牌已轮换，请重试请求",
            false,
        );
    }

    let access_expires_at = now + chrono::Duration::hours(auth_access_token_expiry_hours());
    let access_token = match create_auth_token(
        LocalAuthTokenType::Access,
        serde_json::Map::from_iter([
            ("user_id".to_string(), json!(user.id)),
            ("role".to_string(), json!(user.role)),
            (
                "created_at".to_string(),
                json!(user.created_at.map(|value| value.to_rfc3339())),
            ),
            ("session_id".to_string(), json!(session.id)),
        ]),
        access_expires_at,
    ) {
        Ok(value) => value,
        Err(detail) => {
            return build_auth_internal_error_response(
                "auth_refresh_access_token_create_failed",
                detail,
                true,
            )
        }
    };

    let new_refresh_token = match create_auth_token(
        LocalAuthTokenType::Refresh,
        serde_json::Map::from_iter([
            ("user_id".to_string(), json!(user.id)),
            (
                "created_at".to_string(),
                json!(user.created_at.map(|value| value.to_rfc3339())),
            ),
            ("session_id".to_string(), json!(session.id)),
            ("jti".to_string(), json!(uuid::Uuid::new_v4().to_string())),
        ]),
        now + chrono::Duration::days(AUTH_REFRESH_TOKEN_EXPIRATION_DAYS),
    ) {
        Ok(value) => value,
        Err(detail) => {
            return build_auth_internal_error_response(
                "auth_refresh_token_create_failed",
                detail,
                true,
            )
        }
    };
    let rotated = state
        .rotate_user_session_refresh_token(
            user_id,
            session_id,
            &session.refresh_token_hash,
            &GatewayUserSessionView::hash_refresh_token(&new_refresh_token),
            now,
            now + chrono::Duration::days(AUTH_REFRESH_TOKEN_EXPIRATION_DAYS),
            None,
            auth_user_agent(headers).as_deref(),
        )
        .await;
    match rotated {
        Ok(true) => {}
        Ok(false) => {
            return build_auth_error_response(
                http::StatusCode::CONFLICT,
                "刷新令牌已轮换，请重试请求",
                false,
            )
        }
        Err(err) => {
            return build_auth_internal_error_response(
                "auth_refresh_token_rotation_failed",
                err,
                true,
            )
        }
    }
    let set_cookie = Some(build_auth_refresh_cookie_header(&new_refresh_token));

    build_auth_json_response(
        http::StatusCode::OK,
        json!({
            "access_token": access_token,
            "token_type": "bearer",
            "expires_in": auth_access_token_expiry_hours() * 60 * 60,
        }),
        set_cookie,
    )
}

pub(crate) async fn build_auth_login_success_response(
    state: &AppState,
    headers: &http::HeaderMap,
    client_ip: std::net::IpAddr,
    client_device_id: String,
    user: aether_data_runtime::repository::users::StoredUserAuthRecord,
    expected_password_hash: Option<&str>,
) -> Response<Body> {
    let now = auth_now();
    if expected_password_hash.is_none() {
        if let Err(err) = state.touch_auth_user_last_login(&user.id, now).await {
            return build_auth_internal_error_response("auth_last_login_update_failed", err, false);
        }
    }

    let session_id = Uuid::new_v4().to_string();
    let access_expires_at = now + chrono::Duration::hours(auth_access_token_expiry_hours());
    let refresh_expires_at = now + chrono::Duration::days(AUTH_REFRESH_TOKEN_EXPIRATION_DAYS);
    let access_token = match create_auth_token(
        LocalAuthTokenType::Access,
        serde_json::Map::from_iter([
            ("user_id".to_string(), json!(user.id.clone())),
            ("role".to_string(), json!(user.role.clone())),
            (
                "created_at".to_string(),
                json!(user.created_at.map(|value| value.to_rfc3339())),
            ),
            ("session_id".to_string(), json!(session_id.clone())),
        ]),
        access_expires_at,
    ) {
        Ok(value) => value,
        Err(detail) => {
            return build_auth_internal_error_response(
                "auth_login_access_token_create_failed",
                detail,
                false,
            )
        }
    };
    let refresh_token = match create_auth_token(
        LocalAuthTokenType::Refresh,
        serde_json::Map::from_iter([
            ("user_id".to_string(), json!(user.id.clone())),
            (
                "created_at".to_string(),
                json!(user.created_at.map(|value| value.to_rfc3339())),
            ),
            ("session_id".to_string(), json!(session_id.clone())),
            ("jti".to_string(), json!(Uuid::new_v4().to_string())),
        ]),
        refresh_expires_at,
    ) {
        Ok(value) => value,
        Err(detail) => {
            return build_auth_internal_error_response(
                "auth_login_refresh_token_create_failed",
                detail,
                false,
            )
        }
    };
    let session = match GatewayUserSessionView::new(
        session_id,
        user.id.clone(),
        client_device_id,
        None,
        GatewayUserSessionView::hash_refresh_token(&refresh_token),
        None,
        None,
        Some(now),
        Some(refresh_expires_at),
        None,
        None,
        Some(client_ip.to_string()),
        auth_user_agent(headers),
        Some(now),
        Some(now),
    )
    .and_then(|session| session.with_security_version(user.security_version))
    {
        Ok(value) => value,
        Err(err) => {
            return build_auth_internal_error_response(
                "auth_login_session_build_failed",
                err,
                false,
            )
        }
    };
    let created_result = match expected_password_hash {
        Some(expected_password_hash) => {
            state
                .create_user_session_if_password_matches(session, expected_password_hash)
                .await
        }
        None => state.create_user_session(session).await,
    };
    let created = match created_result {
        Ok(Some(session)) => session,
        Ok(None) => {
            return build_auth_error_response(
                http::StatusCode::UNAUTHORIZED,
                "邮箱或密码错误",
                false,
            );
        }
        Err(err) => {
            return build_auth_internal_error_response(
                "auth_login_session_create_failed",
                err,
                false,
            )
        }
    };

    build_auth_json_response(
        http::StatusCode::OK,
        json!({
            "access_token": access_token,
            "token_type": "bearer",
            "expires_in": auth_access_token_expiry_hours() * 60 * 60,
            "user_id": user.id,
            "email": user.email,
            "username": user.username,
            "role": user.role,
            "session_id": created.id,
        }),
        Some(build_auth_refresh_cookie_header(&refresh_token)),
    )
}

async fn try_auth_logout(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    headers: &http::HeaderMap,
    token_type: LocalAuthTokenType,
) -> Option<Response<Body>> {
    let (token, purpose, session_error, revoke_error) = match token_type {
        LocalAuthTokenType::Access => (
            extract_bearer_token(headers)?,
            SessionUse::Logout,
            "auth_logout_session_lookup_failed",
            "auth_logout_session_revoke_failed",
        ),
        LocalAuthTokenType::Refresh => (
            extract_cookie_value(headers, &auth_refresh_cookie_name())?,
            SessionUse::RefreshCookie,
            "auth_logout_refresh_session_lookup_failed",
            "auth_logout_refresh_session_revoke_failed",
        ),
    };
    let claims = decode_auth_token(&token, token_type).ok()?;
    let ValidatedSession { user, session, now } = match resolve_session(
        state,
        &claims,
        headers,
        request_context.request_query_string.as_deref(),
        purpose,
    )
    .await
    {
        Ok(value) => value,
        Err(SessionError::SessionLookup(err)) => {
            return Some(build_auth_internal_error_response(session_error, err, true))
        }
        Err(SessionError::InvalidDevice) if purpose == SessionUse::RefreshCookie => {
            return Some(invalid_device_response())
        }
        Err(_) => return None,
    };
    if purpose == SessionUse::RefreshCookie && !session.verify_refresh_token(&token, now).0 {
        return None;
    }
    Some(
        match state
            .revoke_user_session(&user.id, &session.id, now, "user_logout")
            .await
        {
            Ok(true) => build_auth_json_response(
                http::StatusCode::OK,
                json!({ "message": "登出成功", "success": true }),
                Some(build_auth_refresh_cookie_clear_header()),
            ),
            Ok(false) => build_auth_internal_error_response(
                revoke_error,
                "auth session was not revoked",
                true,
            ),
            Err(err) => build_auth_internal_error_response(revoke_error, err, true),
        },
    )
}

pub(super) async fn handle_auth_logout(
    state: &AppState,
    request_context: &GatewayPublicRequestContext,
    headers: &http::HeaderMap,
) -> Response<Body> {
    for token_type in [LocalAuthTokenType::Access, LocalAuthTokenType::Refresh] {
        if let Some(response) = try_auth_logout(state, request_context, headers, token_type).await {
            return response;
        }
    }
    build_auth_error_response(http::StatusCode::UNAUTHORIZED, "缺少认证令牌", true)
}
