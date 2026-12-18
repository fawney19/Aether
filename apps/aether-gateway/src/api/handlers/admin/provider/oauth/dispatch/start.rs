use super::super::errors::build_internal_control_error_response;
use super::super::state::{
    admin_provider_oauth_template, build_provider_oauth_start_response,
    generate_provider_oauth_pkce_verifier, is_fixed_provider_type_for_provider_oauth,
    provider_oauth_pkce_s256,
};
use crate::api::handlers::admin::provider::shared::paths::{
    admin_provider_oauth_start_key_id, admin_provider_oauth_start_provider_id,
};
use crate::api::handlers::admin::request::{AdminAppState, AdminRequestContext};
use crate::api::handlers::admin::shared::mark_sensitive_admin_response_no_store;
use crate::providers::provider_key_auth::provider_key_is_oauth_managed;
use crate::GatewayError;
use axum::{
    body::Body,
    http,
    response::{IntoResponse, Response},
    Json,
};

pub(super) async fn handle_admin_provider_oauth_start_key(
    state: &AdminAppState<'_>,
    request_context: &AdminRequestContext<'_>,
) -> Result<Response<Body>, GatewayError> {
    let Some(key_id) = admin_provider_oauth_start_key_id(request_context.path()) else {
        return Ok(build_internal_control_error_response(
            http::StatusCode::NOT_FOUND,
            "Key 不存在",
        ));
    };
    let key = state
        .read_provider_catalog_keys_by_ids(std::slice::from_ref(&key_id))
        .await?
        .into_iter()
        .next();
    let Some(key) = key else {
        return Ok(build_internal_control_error_response(
            http::StatusCode::NOT_FOUND,
            "Key 不存在",
        ));
    };
    let provider_id = key.provider_id.clone();
    let provider = state
        .read_provider_catalog_providers_by_ids(std::slice::from_ref(&provider_id))
        .await?
        .into_iter()
        .next();
    let Some(provider) = provider else {
        return Ok(build_internal_control_error_response(
            http::StatusCode::NOT_FOUND,
            "Provider 不存在",
        ));
    };
    let provider_type = provider.provider_type.trim().to_ascii_lowercase();
    if !provider_key_is_oauth_managed(&key, provider_type.as_str()) {
        return Ok(build_internal_control_error_response(
            http::StatusCode::BAD_REQUEST,
            "该 Key 不是 OAuth 管理账号",
        ));
    }
    if !is_fixed_provider_type_for_provider_oauth(&provider_type) {
        return Ok(build_internal_control_error_response(
            http::StatusCode::BAD_REQUEST,
            "该 Provider 不是固定类型，无法使用 provider-oauth",
        ));
    }
    if provider_type == "windsurf" {
        return Ok(build_internal_control_error_response(
            http::StatusCode::BAD_REQUEST,
            "Windsurf 请使用浏览器登录或导入凭据。",
        ));
    }
    if provider_type == "xai" {
        return Ok(build_internal_control_error_response(
            http::StatusCode::BAD_REQUEST,
            "xAI 请使用设备授权或导入凭据。",
        ));
    }
    let Some(template) = admin_provider_oauth_template(&provider_type) else {
        return Ok(build_internal_control_error_response(
            http::StatusCode::BAD_REQUEST,
            "该 Provider 不支持 OAuth 授权",
        ));
    };
    let Some(principal) = request_context
        .decision()
        .and_then(|decision| decision.admin_principal.as_ref())
    else {
        return Ok(build_internal_control_error_response(
            http::StatusCode::UNAUTHORIZED,
            "管理员身份不可用",
        ));
    };

    let pkce_verifier = template
        .use_pkce
        .then(generate_provider_oauth_pkce_verifier);
    let code_challenge = pkce_verifier.as_deref().map(provider_oauth_pkce_s256);
    let nonce = match state
        .save_provider_oauth_state(
            &key_id,
            &provider_id,
            &provider_type,
            pkce_verifier.as_deref(),
            key.encrypted_auth_config.as_deref(),
            &principal.user_id,
            principal.session_id.as_deref(),
            principal.management_token_id.as_deref(),
        )
        .await
    {
        Ok(nonce) => nonce,
        Err(_) => {
            return Ok(build_internal_control_error_response(
                http::StatusCode::SERVICE_UNAVAILABLE,
                "provider oauth redis unavailable",
            ));
        }
    };

    let payload =
        match build_provider_oauth_start_response(template, &nonce, code_challenge.as_deref()) {
            Ok(payload) => payload,
            Err(_) => {
                return Ok(build_internal_control_error_response(
                    http::StatusCode::SERVICE_UNAVAILABLE,
                    "OAuth 客户端配置不可用",
                ));
            }
        };
    Ok(mark_sensitive_admin_response_no_store(
        Json(payload).into_response(),
    ))
}

pub(super) async fn handle_admin_provider_oauth_start_provider(
    state: &AdminAppState<'_>,
    request_context: &AdminRequestContext<'_>,
) -> Result<Response<Body>, GatewayError> {
    let Some(provider_id) = admin_provider_oauth_start_provider_id(request_context.path()) else {
        return Ok(build_internal_control_error_response(
            http::StatusCode::NOT_FOUND,
            "Provider 不存在",
        ));
    };
    let provider = state
        .read_provider_catalog_providers_by_ids(std::slice::from_ref(&provider_id))
        .await?
        .into_iter()
        .next();
    let Some(provider) = provider else {
        return Ok(build_internal_control_error_response(
            http::StatusCode::NOT_FOUND,
            "Provider 不存在",
        ));
    };
    let provider_type = provider.provider_type.trim().to_ascii_lowercase();
    if !is_fixed_provider_type_for_provider_oauth(&provider_type) {
        return Ok(build_internal_control_error_response(
            http::StatusCode::BAD_REQUEST,
            "该 Provider 不是固定类型，无法使用 provider-oauth",
        ));
    }
    if provider_type == "kiro" {
        return Ok(build_internal_control_error_response(
            http::StatusCode::BAD_REQUEST,
            "Kiro 不支持 OAuth 授权，请使用导入授权。",
        ));
    }
    if provider_type == "windsurf" {
        return Ok(build_internal_control_error_response(
            http::StatusCode::BAD_REQUEST,
            "Windsurf 请使用浏览器登录或导入凭据。",
        ));
    }
    if provider_type == "xai" {
        return Ok(build_internal_control_error_response(
            http::StatusCode::BAD_REQUEST,
            "xAI 请使用设备授权或导入凭据。",
        ));
    }
    let Some(template) = admin_provider_oauth_template(&provider_type) else {
        return Ok(build_internal_control_error_response(
            http::StatusCode::BAD_REQUEST,
            "该 Provider 不支持 OAuth 授权",
        ));
    };
    let Some(principal) = request_context
        .decision()
        .and_then(|decision| decision.admin_principal.as_ref())
    else {
        return Ok(build_internal_control_error_response(
            http::StatusCode::UNAUTHORIZED,
            "管理员身份不可用",
        ));
    };

    let pkce_verifier = template
        .use_pkce
        .then(generate_provider_oauth_pkce_verifier);
    let code_challenge = pkce_verifier.as_deref().map(provider_oauth_pkce_s256);
    let nonce = match state
        .save_provider_oauth_state(
            "",
            &provider_id,
            &provider_type,
            pkce_verifier.as_deref(),
            None,
            &principal.user_id,
            principal.session_id.as_deref(),
            principal.management_token_id.as_deref(),
        )
        .await
    {
        Ok(nonce) => nonce,
        Err(_) => {
            return Ok(build_internal_control_error_response(
                http::StatusCode::SERVICE_UNAVAILABLE,
                "provider oauth redis unavailable",
            ));
        }
    };

    let payload =
        match build_provider_oauth_start_response(template, &nonce, code_challenge.as_deref()) {
            Ok(payload) => payload,
            Err(_) => {
                return Ok(build_internal_control_error_response(
                    http::StatusCode::SERVICE_UNAVAILABLE,
                    "OAuth 客户端配置不可用",
                ));
            }
        };
    Ok(mark_sensitive_admin_response_no_store(
        Json(payload).into_response(),
    ))
}
