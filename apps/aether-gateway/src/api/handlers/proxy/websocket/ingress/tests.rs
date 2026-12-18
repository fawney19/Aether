use axum::http::header::{
    AUTHORIZATION, CONNECTION, COOKIE, HOST, ORIGIN, SEC_WEBSOCKET_KEY, UPGRADE, USER_AGENT,
};
use axum::http::{HeaderMap, HeaderValue, Uri};

use super::{
    websocket_credential_carrier_is_allowed, websocket_log_path, websocket_planning_headers,
    websocket_planning_uri,
};
use crate::identity::GatewayCredentialCarrier;

#[test]
fn planning_uri_removes_query_credentials_without_losing_safe_parameters() {
    let uri: Uri = "/v1/responses?key=downstream-secret&client_hint=a%20b&token=also-secret"
        .parse()
        .expect("request URI should parse");

    let sanitized = websocket_planning_uri(&uri);

    assert_eq!(sanitized.path(), "/v1/responses");
    assert_eq!(sanitized.query(), Some("client_hint=a+b"));
    assert!(!sanitized.to_string().contains("downstream-secret"));
    assert!(!sanitized.to_string().contains("also-secret"));
}

#[test]
fn planning_uri_leaves_an_uncredentialed_query_byte_for_byte_unchanged() {
    let uri: Uri = "/v1/responses?client_hint=a%20b&empty="
        .parse()
        .expect("request URI should parse");

    assert_eq!(websocket_planning_uri(&uri), uri);
}

#[test]
fn planning_headers_drop_client_auth_cookie_and_websocket_transport_state() {
    let mut headers = HeaderMap::new();
    headers.insert(
        AUTHORIZATION,
        HeaderValue::from_static("Bearer client-secret"),
    );
    headers.insert(COOKIE, HeaderValue::from_static("session=client-secret"));
    headers.insert("x-api-key", HeaderValue::from_static("client-secret"));
    headers.insert(HOST, HeaderValue::from_static("gateway.example"));
    headers.insert(
        CONNECTION,
        HeaderValue::from_static("keep-alive, Upgrade, x-connection-secret"),
    );
    headers.insert(UPGRADE, HeaderValue::from_static("websocket"));
    headers.insert(SEC_WEBSOCKET_KEY, HeaderValue::from_static("handshake-key"));
    headers.insert(
        "sec-websocket-future-field",
        HeaderValue::from_static("future-handshake-value"),
    );
    headers.insert(
        "x-connection-secret",
        HeaderValue::from_static("connection-secret"),
    );
    headers.insert(ORIGIN, HeaderValue::from_static("https://client.example"));
    headers.insert(USER_AGENT, HeaderValue::from_static("codex-cli/test"));
    headers.insert("x-client-hint", HeaderValue::from_static("safe"));

    let sanitized = websocket_planning_headers(headers);

    for name in [
        AUTHORIZATION.as_str(),
        COOKIE.as_str(),
        "x-api-key",
        HOST.as_str(),
        CONNECTION.as_str(),
        UPGRADE.as_str(),
        SEC_WEBSOCKET_KEY.as_str(),
        "sec-websocket-future-field",
        "x-connection-secret",
    ] {
        assert!(sanitized.get(name).is_none(), "{name} must not survive");
    }
    assert_eq!(
        sanitized.get(ORIGIN),
        Some(&HeaderValue::from_static("https://client.example"))
    );
    assert_eq!(
        sanitized.get(USER_AGENT),
        Some(&HeaderValue::from_static("codex-cli/test"))
    );
    assert_eq!(
        sanitized.get("x-client-hint"),
        Some(&HeaderValue::from_static("safe"))
    );
}

#[test]
fn websocket_auth_requires_an_explicit_credential_instead_of_cookie_only() {
    assert!(!websocket_credential_carrier_is_allowed(Some(
        GatewayCredentialCarrier::CookieHeader
    )));
    for carrier in [
        None,
        Some(GatewayCredentialCarrier::AuthorizationBearer),
        Some(GatewayCredentialCarrier::XApiKey),
        Some(GatewayCredentialCarrier::ApiKey),
        Some(GatewayCredentialCarrier::XGoogApiKey),
        Some(GatewayCredentialCarrier::QueryKey),
    ] {
        assert!(websocket_credential_carrier_is_allowed(carrier));
    }
}

#[test]
fn live_sideband_access_logs_do_not_retain_the_opaque_call_id() {
    assert_eq!(websocket_log_path("/v1/live"), "/v1/live");
    assert_eq!(
        websocket_log_path("/v1/live/rtc_secret_opaque"),
        "/v1/live/{call_id}"
    );
}
