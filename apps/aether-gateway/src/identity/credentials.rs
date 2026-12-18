use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::http::Uri;
use sha2::{Digest, Sha256};
use url::form_urlencoded;

use crate::api::headers::{decoded_request_body_bytes, header_value_str, is_json_request};
use crate::execution::serving::extract_gemini_model_from_path;

use super::types::{
    GatewayCredentialBundle, GatewayCredentialCarrier, GatewayExtractedCredentials,
    GatewayPrimaryCredential, GatewayTrustedAdminHeaders, GatewayTrustedAuthHeaders,
};
use crate::api::control::GatewayControlDecision;

pub(crate) fn extract_requested_model(
    decision: &GatewayControlDecision,
    uri: &Uri,
    headers: &http::HeaderMap,
    body: &Bytes,
) -> Option<String> {
    if decision.route_family.as_deref() == Some("gemini") {
        if let Some(model) = extract_gemini_requested_model_from_path(uri.path()) {
            return Some(model);
        }
    }

    if !is_json_request(headers) || body.is_empty() {
        return None;
    }
    let body = decoded_request_body_bytes(headers, body.as_ref()).ok()?;
    serde_json::from_slice::<serde_json::Value>(body.as_ref())
        .ok()
        .and_then(|payload| {
            payload
                .get("model")
                .and_then(|value| value.as_str())
                .map(|value| value.trim().to_string())
        })
        .filter(|value| !value.is_empty())
}

fn extract_gemini_requested_model_from_path(path: &str) -> Option<String> {
    let model = extract_gemini_model_from_path(path)?;
    Some(
        model
            .split_once("/operations/")
            .map(|(model, _)| model)
            .unwrap_or(model.as_str())
            .to_string(),
    )
}

pub(super) fn extract_request_credentials(
    headers: &http::HeaderMap,
    uri: &Uri,
    auth_endpoint_signature: &str,
) -> GatewayExtractedCredentials {
    extract_request_credentials_with_trusted_auth(headers, uri, auth_endpoint_signature, cfg!(test))
}

pub(super) fn extract_request_credentials_with_trusted_auth(
    headers: &http::HeaderMap,
    uri: &Uri,
    auth_endpoint_signature: &str,
    trusted_auth_verified: bool,
) -> GatewayExtractedCredentials {
    let bundle = GatewayCredentialBundle {
        authorization_bearer: unique_header_value_str(
            headers,
            http::header::AUTHORIZATION.as_str(),
        )
        .as_deref()
        .and_then(extract_bearer_token)
        .map(ToOwned::to_owned),
        x_api_key: header_value_str(headers, "x-api-key"),
        api_key: header_value_str(headers, "api-key"),
        x_goog_api_key: header_value_str(headers, "x-goog-api-key"),
        query_key: extract_query_api_key(uri),
        cookie_header: header_value_str(headers, http::header::COOKIE.as_str()),
    };
    let trusted_headers = extract_trusted_auth_headers(headers, trusted_auth_verified);
    let trusted_admin_headers = extract_trusted_admin_headers(headers);
    let primary = select_primary_credential(auth_endpoint_signature, &bundle);

    GatewayExtractedCredentials {
        trusted_headers,
        trusted_admin_headers,
        bundle,
        primary,
    }
}

fn unique_header_value_str(headers: &http::HeaderMap, key: &str) -> Option<String> {
    let mut values = headers.get_all(key).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    value
        .to_str()
        .ok()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

pub(crate) fn resolve_gateway_credential_carrier(
    headers: &http::HeaderMap,
    uri: &Uri,
    auth_endpoint_signature: &str,
) -> Option<GatewayCredentialCarrier> {
    extract_request_credentials(headers, uri, auth_endpoint_signature)
        .primary
        .map(|credential| match credential {
            GatewayPrimaryCredential::ProviderApiKey { carrier, .. }
            | GatewayPrimaryCredential::BearerToken { carrier, .. }
            | GatewayPrimaryCredential::CookieHeader { carrier, .. } => carrier,
        })
}

#[cfg(test)]
fn has_trusted_gateway_marker(headers: &http::HeaderMap) -> bool {
    header_value_str(headers, crate::api::constants::GATEWAY_HEADER)
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .starts_with("rust-phase3")
}

pub(super) fn build_auth_context_cache_key(
    headers: &http::HeaderMap,
    uri: &Uri,
    auth_endpoint_signature: &str,
) -> Option<String> {
    build_auth_context_cache_key_with_trusted_auth(
        headers,
        uri,
        auth_endpoint_signature,
        cfg!(test),
    )
}

pub(super) fn build_auth_context_cache_key_with_trusted_auth(
    headers: &http::HeaderMap,
    uri: &Uri,
    auth_endpoint_signature: &str,
    trusted_auth_verified: bool,
) -> Option<String> {
    let signature = auth_endpoint_signature.trim();
    if signature.is_empty() {
        return None;
    }

    let extracted = extract_request_credentials_with_trusted_auth(
        headers,
        uri,
        signature,
        trusted_auth_verified,
    );
    let trusted_headers = extracted.trusted_headers;
    let bundle = extracted.bundle;
    if bundle.authorization_bearer.is_none()
        && bundle.x_api_key.is_none()
        && bundle.api_key.is_none()
        && bundle.x_goog_api_key.is_none()
        && bundle.query_key.is_none()
        && bundle.cookie_header.is_none()
        && trusted_headers.is_none()
    {
        return None;
    }

    let (trusted_user_id, trusted_api_key_id, trusted_balance_remaining, trusted_access_allowed) =
        trusted_headers
            .map(|trusted| {
                (
                    trusted.user_id,
                    trusted.api_key_id,
                    trusted
                        .balance_remaining
                        .map(|value| value.to_string())
                        .unwrap_or_default(),
                    trusted
                        .access_allowed
                        .map(|value| value.to_string())
                        .unwrap_or_default(),
                )
            })
            .unwrap_or_default();

    let raw_cache_identity = format!(
        "{signature}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
        bundle.authorization_bearer.unwrap_or_default(),
        bundle.x_api_key.unwrap_or_default(),
        bundle.api_key.unwrap_or_default(),
        bundle.x_goog_api_key.unwrap_or_default(),
        bundle.query_key.unwrap_or_default(),
        bundle.cookie_header.unwrap_or_default(),
        trusted_user_id,
        trusted_api_key_id,
        trusted_balance_remaining,
        trusted_access_allowed,
    );
    let mut hasher = Sha256::new();
    hasher.update(raw_cache_identity.as_bytes());
    Some(format!("auth-context:sha256:{:x}", hasher.finalize()))
}

fn extract_trusted_auth_headers(
    headers: &http::HeaderMap,
    trusted_auth_verified: bool,
) -> Option<GatewayTrustedAuthHeaders> {
    if !trusted_auth_verified {
        return None;
    }
    #[cfg(test)]
    if !header_value_str(headers, crate::api::constants::GATEWAY_HEADER)
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .starts_with("rust-phase3")
    {
        return None;
    }
    let user_id = header_value_str(headers, crate::api::constants::TRUSTED_AUTH_USER_ID_HEADER)
        .filter(|value| !value.is_empty())?;
    let api_key_id = header_value_str(
        headers,
        crate::api::constants::TRUSTED_AUTH_API_KEY_ID_HEADER,
    )
    .filter(|value| !value.is_empty())?;
    let balance_remaining =
        header_value_str(headers, crate::api::constants::TRUSTED_AUTH_BALANCE_HEADER)
            .as_deref()
            .and_then(parse_f64_header);
    let access_allowed = header_value_str(
        headers,
        crate::api::constants::TRUSTED_AUTH_ACCESS_ALLOWED_HEADER,
    )
    .as_deref()
    .and_then(parse_bool_header);

    Some(GatewayTrustedAuthHeaders {
        user_id,
        api_key_id,
        balance_remaining,
        access_allowed,
    })
}

#[cfg(not(test))]
pub(super) fn extract_trusted_admin_headers(
    _headers: &http::HeaderMap,
) -> Option<GatewayTrustedAdminHeaders> {
    // The public gateway has no authenticated upstream that is allowed to
    // assert an administrator principal. `x-aether-gateway` is also emitted
    // on public responses, so it cannot serve as proof that these headers were
    // produced by a trusted hop. Production requests must authenticate with a
    // real admin session or management bearer token instead.
    None
}

#[cfg(test)]
pub(super) fn extract_trusted_admin_headers(
    headers: &http::HeaderMap,
) -> Option<GatewayTrustedAdminHeaders> {
    if !has_trusted_gateway_marker(headers) {
        return None;
    }
    let user_id = header_value_str(headers, crate::api::constants::TRUSTED_ADMIN_USER_ID_HEADER)?
        .trim()
        .to_string();
    if user_id.is_empty() {
        return None;
    }
    let user_role = header_value_str(
        headers,
        crate::api::constants::TRUSTED_ADMIN_USER_ROLE_HEADER,
    )?
    .trim()
    .to_string();
    if !crate::identity::roles::can_access_admin_console(&user_role) {
        return None;
    }
    let session_id = header_value_str(
        headers,
        crate::api::constants::TRUSTED_ADMIN_SESSION_ID_HEADER,
    )
    .map(|value| value.trim().to_string())
    .filter(|value| !value.is_empty());
    let management_token_id = header_value_str(
        headers,
        crate::api::constants::TRUSTED_ADMIN_MANAGEMENT_TOKEN_ID_HEADER,
    )
    .map(|value| value.trim().to_string())
    .filter(|value| !value.is_empty());
    if session_id.is_none() && management_token_id.is_none() {
        return None;
    }

    Some(GatewayTrustedAdminHeaders {
        user_id,
        user_role,
        session_id,
        management_token_id,
    })
}

fn select_primary_credential(
    auth_endpoint_signature: &str,
    bundle: &GatewayCredentialBundle,
) -> Option<GatewayPrimaryCredential> {
    let signature = auth_endpoint_signature.trim().to_ascii_lowercase();
    if signature.starts_with("gemini:") {
        return select_gemini_credential(bundle);
    }
    if signature.starts_with("antigravity:") {
        return select_antigravity_credential(bundle);
    }
    if signature.starts_with("claude:") {
        return select_claude_messages_credential(bundle);
    }
    if signature.starts_with("openai:") || signature.starts_with("codex:") {
        return select_openai_credential(bundle);
    }
    if signature.starts_with("aether:") {
        return select_openai_credential(bundle);
    }

    select_generic_credential(bundle)
}

fn select_antigravity_credential(
    bundle: &GatewayCredentialBundle,
) -> Option<GatewayPrimaryCredential> {
    first_provider_api_key(
        bundle,
        &[
            GatewayCredentialCarrier::XApiKey,
            GatewayCredentialCarrier::ApiKey,
        ],
    )
    .or_else(|| first_bearer_token(bundle))
    .or_else(|| select_cookie_credential(bundle))
}

fn select_openai_credential(bundle: &GatewayCredentialBundle) -> Option<GatewayPrimaryCredential> {
    first_provider_api_key(
        bundle,
        &[
            GatewayCredentialCarrier::AuthorizationBearer,
            GatewayCredentialCarrier::XApiKey,
            GatewayCredentialCarrier::ApiKey,
            GatewayCredentialCarrier::XGoogApiKey,
            GatewayCredentialCarrier::QueryKey,
        ],
    )
    .or_else(|| select_cookie_credential(bundle))
}

fn select_claude_messages_credential(
    bundle: &GatewayCredentialBundle,
) -> Option<GatewayPrimaryCredential> {
    first_provider_api_key(
        bundle,
        &[
            GatewayCredentialCarrier::XApiKey,
            GatewayCredentialCarrier::ApiKey,
            GatewayCredentialCarrier::AuthorizationBearer,
        ],
    )
    .or_else(|| first_bearer_token(bundle))
    .or_else(|| select_cookie_credential(bundle))
}

fn select_gemini_credential(bundle: &GatewayCredentialBundle) -> Option<GatewayPrimaryCredential> {
    first_provider_api_key(
        bundle,
        &[
            GatewayCredentialCarrier::QueryKey,
            GatewayCredentialCarrier::XGoogApiKey,
            GatewayCredentialCarrier::XApiKey,
            GatewayCredentialCarrier::ApiKey,
        ],
    )
    .or_else(|| first_bearer_token(bundle))
    .or_else(|| select_cookie_credential(bundle))
}

fn select_generic_credential(bundle: &GatewayCredentialBundle) -> Option<GatewayPrimaryCredential> {
    first_bearer_token(bundle)
        .or_else(|| {
            first_provider_api_key(
                bundle,
                &[
                    GatewayCredentialCarrier::XApiKey,
                    GatewayCredentialCarrier::ApiKey,
                    GatewayCredentialCarrier::XGoogApiKey,
                    GatewayCredentialCarrier::QueryKey,
                ],
            )
        })
        .or_else(|| select_cookie_credential(bundle))
}

fn first_provider_api_key(
    bundle: &GatewayCredentialBundle,
    carriers: &[GatewayCredentialCarrier],
) -> Option<GatewayPrimaryCredential> {
    for carrier in carriers {
        if let Some(raw) = credential_value(bundle, *carrier) {
            return Some(GatewayPrimaryCredential::ProviderApiKey {
                raw,
                carrier: *carrier,
            });
        }
    }
    None
}

fn first_bearer_token(bundle: &GatewayCredentialBundle) -> Option<GatewayPrimaryCredential> {
    credential_value(bundle, GatewayCredentialCarrier::AuthorizationBearer).map(|raw| {
        GatewayPrimaryCredential::BearerToken {
            raw,
            carrier: GatewayCredentialCarrier::AuthorizationBearer,
        }
    })
}

fn select_cookie_credential(bundle: &GatewayCredentialBundle) -> Option<GatewayPrimaryCredential> {
    credential_value(bundle, GatewayCredentialCarrier::CookieHeader).map(|raw| {
        GatewayPrimaryCredential::CookieHeader {
            raw,
            carrier: GatewayCredentialCarrier::CookieHeader,
        }
    })
}

fn credential_value(
    bundle: &GatewayCredentialBundle,
    carrier: GatewayCredentialCarrier,
) -> Option<String> {
    match carrier {
        GatewayCredentialCarrier::AuthorizationBearer => bundle.authorization_bearer.clone(),
        GatewayCredentialCarrier::XApiKey => bundle.x_api_key.clone(),
        GatewayCredentialCarrier::ApiKey => bundle.api_key.clone(),
        GatewayCredentialCarrier::XGoogApiKey => bundle.x_goog_api_key.clone(),
        GatewayCredentialCarrier::QueryKey => bundle.query_key.clone(),
        GatewayCredentialCarrier::CookieHeader => bundle.cookie_header.clone(),
    }
}

fn extract_query_api_key(uri: &Uri) -> Option<String> {
    let query = uri.query()?;
    form_urlencoded::parse(query.as_bytes())
        .find(|(key, value)| key == "key" && !value.trim().is_empty())
        .map(|(_, value)| value.into_owned())
}

fn extract_bearer_token(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    let (scheme, token) = trimmed.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    if token.is_empty() || token.chars().any(char::is_whitespace) {
        None
    } else {
        Some(token)
    }
}

pub(super) fn hash_api_key(value: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(value.as_bytes());
    format!("{:x}", hasher.finalize())
}

pub(super) fn contains_string(items: &[String], target: &str) -> bool {
    items
        .iter()
        .any(|item| item.trim().eq_ignore_ascii_case(target.trim()))
}

pub(super) fn parse_bool_header(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Some(true),
        "false" | "0" | "no" => Some(false),
        _ => None,
    }
}

pub(super) fn parse_f64_header(value: &str) -> Option<f64> {
    value.trim().parse::<f64>().ok()
}

pub(super) fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests;
