use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use axum::{
    body::Body,
    http::{header, Response, StatusCode},
    routing::post,
    Router,
};
use base64::Engine as _;

use super::{
    control_plane_reqwest_error_kind, normalize_control_plane_base_url, ControlPlaneClient,
};
use aether_gateway_tunnel::{TUNNEL_HEARTBEAT_PATH, TUNNEL_NODE_STATUS_PATH};

#[test]
fn control_plane_base_url_rejects_credential_and_request_components() {
    for value in [
        "https://user:secret@gateway.example",
        "https://gateway.example?token=secret",
        "https://gateway.example/control#fragment",
        "file:///tmp/gateway",
        "",
    ] {
        assert!(
            normalize_control_plane_base_url(value).is_none(),
            "unsafe control-plane URL should be rejected: {value:?}"
        );
    }
}

#[test]
fn control_plane_base_url_preserves_deployment_path_and_trims_slashes() {
    assert_eq!(
        normalize_control_plane_base_url(" https://gateway.example/control/// "),
        Some("https://gateway.example/control".to_string())
    );
    assert_eq!(
        normalize_control_plane_base_url("http://127.0.0.1:8084/"),
        Some("http://127.0.0.1:8084".to_string())
    );
}

#[tokio::test]
async fn control_plane_transport_errors_do_not_render_request_url() {
    let error = reqwest::Client::new()
        .get("ftp://user:secret@example.invalid/control-plane")
        .send()
        .await
        .expect_err("unsupported control-plane scheme should fail before a request");
    let rendered = format!(
        "control-plane request failed ({})",
        control_plane_reqwest_error_kind(&error)
    );
    assert!(!rendered.contains("secret"));
    assert!(!rendered.contains("example.invalid"));
    assert!(rendered.starts_with("control-plane request failed ("));
}

#[tokio::test]
async fn signed_control_plane_requests_never_follow_redirects() {
    let redirected_hits = Arc::new(AtomicUsize::new(0));
    let redirected_hits_for_route = Arc::clone(&redirected_hits);
    let redirected_listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("redirect target listener should bind");
    let redirected_addr = redirected_listener
        .local_addr()
        .expect("redirect target address should resolve");
    let redirected_app = Router::new().fallback(move || {
        let hits = Arc::clone(&redirected_hits_for_route);
        async move {
            hits.fetch_add(1, Ordering::SeqCst);
            StatusCode::OK
        }
    });
    let redirected_server = tokio::spawn(async move {
        axum::serve(redirected_listener, redirected_app)
            .await
            .expect("redirect target server should run");
    });

    let source_listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("redirect source listener should bind");
    let source_addr = source_listener
        .local_addr()
        .expect("redirect source address should resolve");
    let location = format!("http://{redirected_addr}/captured");
    let redirect = move || {
        let location = location.clone();
        async move {
            Response::builder()
                .status(StatusCode::TEMPORARY_REDIRECT)
                .header(header::LOCATION, location)
                .body(Body::empty())
                .expect("redirect response should build")
        }
    };
    let source_app = Router::new()
        .route(TUNNEL_HEARTBEAT_PATH, post(redirect.clone()))
        .route(TUNNEL_NODE_STATUS_PATH, post(redirect));
    let source_server = tokio::spawn(async move {
        axum::serve(source_listener, source_app)
            .await
            .expect("redirect source server should run");
    });

    let client = ControlPlaneClient::new(format!("http://{source_addr}"));
    let key = base64::engine::general_purpose::STANDARD.encode([7_u8; 32]);
    let heartbeat = client
        .heartbeat_ack(
            "node-1",
            Some(&key),
            "generation-1",
            br#"{"node_id":"node-1"}"#,
        )
        .await
        .expect_err("heartbeat redirect should be returned as an error");
    assert!(heartbeat.contains("307 Temporary Redirect"));
    let status = client
        .push_node_status("node-1", Some(&key), "generation-1", true, 1, 1)
        .await
        .expect_err("node-status redirect should be returned as an error");
    assert!(status.contains("307 Temporary Redirect"));
    assert_eq!(redirected_hits.load(Ordering::SeqCst), 0);

    source_server.abort();
    redirected_server.abort();
}
