use super::{
    build_server_chan_client, is_safe_server_chan_send_key, read_server_chan_push_config,
    render_server_chan_desp, server_chan_request_error_message,
    server_chan_response_body_error_message, server_chan_response_failure_message,
    validate_server_chan_resolved_addresses, LEGACY_SERVER_CHAN_SEND_KEY_KEY,
};
use crate::api::handlers::shared::decrypt_system_config_secret;
use crate::data::GatewayDataState;
use crate::AppState;
use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;
use axum::{
    http::{header, StatusCode},
    response::IntoResponse,
    routing::post,
    Router,
};
use std::net::SocketAddr;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

#[tokio::test]
async fn legacy_send_key_is_migrated_at_its_original_config_key() {
    let plaintext = "SCT-legacy-plaintext-send-key";
    let data = GatewayDataState::disabled()
        .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY)
        .with_system_config_values_for_tests([(
            LEGACY_SERVER_CHAN_SEND_KEY_KEY.to_string(),
            serde_json::json!(plaintext),
        )]);
    let mut state = AppState::new().expect("gateway state should build");
    state.replace_data_state(Arc::new(data));

    let config = read_server_chan_push_config(&state)
        .await
        .expect("legacy config should read");
    assert_eq!(config.send_key.as_deref(), Some(plaintext));

    let stored = state
        .read_system_config_json_value_strong(LEGACY_SERVER_CHAN_SEND_KEY_KEY)
        .await
        .expect("migrated legacy key should read")
        .and_then(|value| value.as_str().map(ToOwned::to_owned))
        .expect("migrated legacy key should remain a string");
    assert_ne!(stored, plaintext);
    assert_eq!(
        decrypt_system_config_secret(&state, LEGACY_SERVER_CHAN_SEND_KEY_KEY, &stored)
            .expect("migrated legacy key should decrypt"),
        plaintext
    );
}

#[tokio::test]
async fn server_chan_client_never_forwards_send_key_across_redirects() {
    let redirected_hits = Arc::new(AtomicUsize::new(0));
    let redirected_hits_for_route = Arc::clone(&redirected_hits);
    let redirected_listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("redirect target listener");
    let redirected_addr = redirected_listener
        .local_addr()
        .expect("redirect target addr");
    let redirected_app = Router::new().route(
        "/capture",
        post(move || {
            let hits = Arc::clone(&redirected_hits_for_route);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                StatusCode::OK
            }
        }),
    );
    let redirected_server = tokio::spawn(async move {
        axum::serve(redirected_listener, redirected_app)
            .await
            .expect("redirect target server");
    });

    let source_listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("redirect source listener");
    let source_addr = source_listener.local_addr().expect("redirect source addr");
    let location = format!("http://{redirected_addr}/capture");
    let source_app = Router::new().route(
        "/SCT-secret-send-key.send",
        post(move || {
            let location = location.clone();
            async move { (StatusCode::FOUND, [(header::LOCATION, location)]).into_response() }
        }),
    );
    let source_server = tokio::spawn(async move {
        axum::serve(source_listener, source_app)
            .await
            .expect("redirect source server");
    });

    let response = build_server_chan_client()
        .expect("client")
        .post(format!("http://{source_addr}/SCT-secret-send-key.send"))
        .send()
        .await
        .expect("redirect response");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(redirected_hits.load(Ordering::SeqCst), 0);

    source_server.abort();
    redirected_server.abort();
}

#[tokio::test]
async fn server_chan_transport_error_does_not_expose_send_key_url() {
    let send_key = "SCT-secret-send-key";
    let error = reqwest::Client::new()
        .post(format!("ftp://sctapi.ftqq.com/{send_key}.send"))
        .send()
        .await
        .expect_err("unsupported URL scheme should fail before network I/O");

    let message = server_chan_request_error_message(&error);
    assert!(message.starts_with("Server Chan request failed ("));
    assert!(!message.contains(send_key));
    assert!(!message.contains("sctapi.ftqq.com"));
    assert!(!message.contains(".send"));

    let body_error = aether_http::ResponseBodyReadError::Read(error);
    let message = server_chan_response_body_error_message(&body_error);
    assert!(message.starts_with("Server Chan response read failed ("));
    assert!(!message.contains(send_key));
    assert!(!message.contains("sctapi.ftqq.com"));
    assert!(!message.contains(".send"));
}

#[test]
fn server_chan_dns_answers_must_be_public() {
    assert!(validate_server_chan_resolved_addresses(
        &[SocketAddr::from(([1, 1, 1, 1], 443))],
        false,
    )
    .is_ok());
    for address in [
        SocketAddr::from(([127, 0, 0, 1], 443)),
        SocketAddr::from(([10, 0, 0, 1], 443)),
        SocketAddr::from(([169, 254, 169, 254], 443)),
    ] {
        assert!(
            validate_server_chan_resolved_addresses(&[address], false).is_err(),
            "private Server Chan DNS answer should be rejected: {address}"
        );
    }
    assert!(validate_server_chan_resolved_addresses(&[], false).is_err());
}

#[test]
fn server_chan_dns_allows_benchmarking_ip_for_builtin_host() {
    let fake = SocketAddr::from(([198, 18, 75, 234], 443));
    assert!(validate_server_chan_resolved_addresses(&[fake], true).is_ok());
    assert!(validate_server_chan_resolved_addresses(
        &[fake, SocketAddr::from(([127, 0, 0, 1], 443))],
        true,
    )
    .is_err());
    assert!(validate_server_chan_resolved_addresses(&[fake], false).is_err());
}

#[test]
fn server_chan_failure_response_does_not_expose_arbitrary_body() {
    let secret_body = "upstream echoed SCT-secret-send-key and internal details";
    let message = server_chan_response_failure_message(http::StatusCode::BAD_GATEWAY, secret_body)
        .expect("non-success response should fail");
    assert_eq!(message, "Server Chan returned HTTP 502 Bad Gateway");
    assert!(!message.contains(secret_body));
    assert!(!message.contains("SCT-secret-send-key"));

    let message = server_chan_response_failure_message(
        http::StatusCode::OK,
        r#"{"code":"SCT-secret-send-key","message":"internal details"}"#,
    )
    .expect("non-zero business response should fail");
    assert_eq!(message, "Server Chan returned failure");
}

#[test]
fn server_chan_send_key_cannot_escape_the_request_path() {
    assert!(is_safe_server_chan_send_key("SCT123abc-._"));
    for unsafe_key in [
        "SCT/other",
        "SCT?token=secret",
        "SCT#fragment",
        "SCT\\other",
        "SCT key",
        "SCT\r\nX-Injected: yes",
    ] {
        assert!(
            !is_safe_server_chan_send_key(unsafe_key),
            "unsafe key: {unsafe_key:?}"
        );
    }
}

#[test]
fn server_chan_desp_uses_template_when_provided() {
    let rendered =
        render_server_chan_desp(Some("**{title}**\n\n{body}\n\n--end--"), "告警", "原始正文")
            .expect("template should render");
    assert_eq!(rendered, "**告警**\n\n原始正文\n\n--end--");
}

#[test]
fn server_chan_desp_falls_back_to_markdown_body_for_empty_template() {
    assert_eq!(
        render_server_chan_desp(None, "告警", "原始正文").expect("fallback should render"),
        "原始正文"
    );
    assert_eq!(
        render_server_chan_desp(Some("   "), "告警", "原始正文").expect("fallback should render"),
        "原始正文"
    );
}

#[test]
fn server_chan_desp_rejects_expansion_bombs_and_oversized_content() {
    let template = "{body}".repeat(super::MAX_SERVER_CHAN_TEMPLATE_BYTES / 6 + 1);
    assert!(render_server_chan_desp(Some(&template), "告警", "正文").is_err());
    let body = "x".repeat(super::MAX_SERVER_CHAN_BODY_BYTES + 1);
    assert!(render_server_chan_desp(None, "告警", &body).is_err());
}
