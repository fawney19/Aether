use super::super::hub::ProxyConn;
use super::super::{protocol, AppState, ConnConfig, ControlPlaneClient, RelayRequestAuthenticated};
use super::{
    is_rollout_probe_request, relay_header_timeout, relay_request, tunnel_error_response, Body,
    HeaderMap, Request, SocketAddr, StatusCode, TUNNEL_ERROR_HEADER,
};
use crate::background::maintenance::start_proxy_upgrade_rollout;
use crate::data::GatewayDataState;
use aether_contracts::tunnel_security::TUNNEL_SECURITY_NON_TLS_REQUIRED;
use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;
use aether_data_runtime::repository::proxy_nodes::{
    InMemoryProxyNodeRepository, ProxyNodeHeartbeatMutation, ProxyNodeWriteRepository,
    StoredProxyNode,
};
use axum::extract::ws::Message;
use axum::extract::{ConnectInfo, Path, State};
use axum::response::IntoResponse;
use bytes::Bytes;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

const LOCAL_TUNNEL_TEST_PSK: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";
const LOCAL_TUNNEL_TEST_GENERATION: &str = "local-relay-test-generation-1";

#[tokio::test]
async fn relay_error_response_drops_internal_and_peer_details() {
    let response = tunnel_error_response(
        StatusCode::BAD_GATEWAY,
        "https://attacker.invalid/?token=header-secret",
        "Bearer body-secret at http://10.0.0.8/private\r\nx-injected: true",
    );

    assert_eq!(
        response
            .headers()
            .get(TUNNEL_ERROR_HEADER)
            .and_then(|value| value.to_str().ok()),
        Some("relay")
    );
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("relay error response body should read");
    assert_eq!(body.as_ref(), b"tunnel relay failed");
    let body = String::from_utf8_lossy(&body);
    assert!(!body.contains("body-secret"));
    assert!(!body.contains("10.0.0.8"));
    assert!(!body.contains("x-injected"));
}

#[test]
fn rollout_probe_marker_is_only_trusted_from_a_forwarding_gateway() {
    let mut headers = HeaderMap::new();
    headers.insert(
        crate::infrastructure::tunnel::TUNNEL_RELAY_ROLLOUT_PROBE_HEADER,
        crate::infrastructure::tunnel::TUNNEL_RELAY_ROLLOUT_PROBE_VALUE
            .parse()
            .expect("probe marker should be a valid header"),
    );

    assert!(!is_rollout_probe_request(&headers, false));
    assert!(is_rollout_probe_request(&headers, true));
}

fn test_app_state() -> AppState {
    AppState::new(
        ControlPlaneClient::disabled(),
        ConnConfig {
            ping_interval: Duration::from_secs(15),
            idle_timeout: Duration::from_secs(0),
            outbound_queue_capacity: 128,
        },
        128,
    )
}

async fn authenticated_request(envelope: Vec<u8>) -> Request {
    let spool =
        crate::infrastructure::tunnel::prepare_owner_relay_request_body(Body::from(envelope))
            .await
            .expect("relay envelope should prepare");
    let mut request = Request::builder()
        .body(Body::empty())
        .expect("request should build");
    request.extensions_mut().insert(RelayRequestAuthenticated);
    request.extensions_mut().insert(spool);
    request
}

#[tokio::test]
async fn cancelled_relays_reset_streams_during_upload_and_header_wait() {
    for direct in [true, false] {
        for during_upload in [true, false] {
            let repository = Arc::new(InMemoryProxyNodeRepository::seed(vec![
                sample_connected_proxy_node("node-123"),
            ]));
            let data = Arc::new(
                GatewayDataState::with_proxy_node_repository_for_tests(repository)
                    .with_system_config_values_for_tests(Vec::<(String, serde_json::Value)>::new())
                    .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
            );
            let state = test_app_state().with_data(data);
            let (proxy_tx, mut proxy_rx) = aether_runtime_base::bounded_queue(8);
            let (proxy_close_tx, _) = watch::channel(false);
            let connection = Arc::new(
                ProxyConn::new(
                    500,
                    "node-123".into(),
                    "Node 123".into(),
                    proxy_tx,
                    proxy_close_tx,
                    16,
                    3,
                )
                .with_tunnel_generation(LOCAL_TUNNEL_TEST_GENERATION.to_string())
                .with_authenticated_key(LOCAL_TUNNEL_TEST_PSK.to_string())
                .with_settings(protocol::SettingsPayload {
                    initial_stream_window_bytes: 128,
                    min_window_update_bytes: 32,
                    drain_deadline_ms: 1000,
                }),
            );
            state.hub.register_proxy(Arc::clone(&connection));
            let meta = protocol::RequestMeta {
                provider_id: None,
                endpoint_id: None,
                key_id: None,
                method: "POST".into(),
                url: "https://example.com/".into(),
                headers: HashMap::new(),
                stream: true,
                request_timeout_ms: None,
                stream_first_byte_timeout_ms: None,
                timeout: 30,
                follow_redirects: None,
                http1_only: false,
                transport_profile: None,
            };
            let body = Bytes::from(vec![b'x'; if during_upload { 256 } else { 0 }]);
            let relay = tokio::spawn(async move {
                if direct {
                    let _response = super::open_direct_relay_stream(&state, "node-123", meta, body)
                        .await
                        .unwrap();
                } else {
                    let request = authenticated_request(encode_relay_envelope(&meta, &body)).await;
                    let _response = relay_request(
                        Path("node-123".into()),
                        State(state),
                        ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4242))),
                        request,
                    )
                    .await;
                }
            });
            recv_tunnel_test_frame(&mut proxy_rx, "request headers").await;
            recv_tunnel_test_frame(&mut proxy_rx, "request body").await;
            relay.abort();
            assert!(relay.await.unwrap_err().is_cancelled());
            let Message::Binary(frame) = recv_tunnel_test_frame(&mut proxy_rx, "reset").await
            else {
                panic!("expected binary reset frame")
            };
            let frame = aether_contracts::tunnel::Frame::decode(frame).unwrap();
            assert_eq!(
                frame.msg_type,
                aether_contracts::tunnel::MsgType::ResetStream
            );
            assert_eq!(
                connection
                    .stream_count
                    .load(std::sync::atomic::Ordering::Relaxed),
                0
            );
            assert!(connection.is_available());
        }
    }
}

#[test]
fn relay_header_timeout_ignores_request_timeout_for_stream_requests() {
    let meta = protocol::RequestMeta {
        provider_id: None,
        endpoint_id: None,
        key_id: None,
        method: "GET".to_string(),
        url: "https://example.com/stream".to_string(),
        headers: HashMap::new(),
        stream: true,
        request_timeout_ms: Some(90_000),
        stream_first_byte_timeout_ms: None,
        timeout: 7,
        follow_redirects: None,
        http1_only: false,
        transport_profile: None,
    };

    assert_eq!(relay_header_timeout(&meta), Duration::from_secs(7));
}

#[test]
fn relay_header_timeout_keeps_the_protocol_maximum_for_non_stream_requests() {
    let meta = protocol::RequestMeta {
        provider_id: None,
        endpoint_id: None,
        key_id: None,
        method: "POST".to_string(),
        url: "https://example.com/responses".to_string(),
        headers: HashMap::new(),
        stream: false,
        request_timeout_ms: Some(aether_contracts::MAX_EXECUTION_REQUEST_TIMEOUT_MS),
        stream_first_byte_timeout_ms: None,
        timeout: 60,
        follow_redirects: None,
        http1_only: false,
        transport_profile: None,
    };

    assert_eq!(
        relay_header_timeout(&meta),
        Duration::from_millis(aether_contracts::MAX_EXECUTION_REQUEST_TIMEOUT_MS)
    );
}

fn sample_connected_proxy_node(node_id: &str) -> StoredProxyNode {
    StoredProxyNode::new(
        node_id.to_string(),
        format!("proxy-{node_id}"),
        "127.0.0.1".to_string(),
        0,
        false,
        "online".to_string(),
        30,
        0,
        0,
        0,
        0,
        0,
        true,
        true,
        0,
    )
    .expect("node should build")
    .with_runtime_fields(
        Some("test".to_string()),
        None,
        Some(1_800_000_000),
        None,
        Some(json!({
            "tunnel_security": {
                "mode": TUNNEL_SECURITY_NON_TLS_REQUIRED,
                "encryption_key": LOCAL_TUNNEL_TEST_PSK,
            }
        })),
        None,
        None,
        Some(1_800_000_000),
        None,
        Some(1_800_000_000),
        Some(1_800_000_000),
    )
    .with_tunnel_generation(LOCAL_TUNNEL_TEST_GENERATION.to_string())
}

async fn recv_tunnel_test_frame(
    proxy_rx: &mut aether_runtime_base::BoundedQueueReceiver<Message>,
    description: &str,
) -> Message {
    tokio::time::timeout(Duration::from_secs(5), proxy_rx.recv())
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {description}"))
        .unwrap_or_else(|| panic!("proxy channel closed before {description}"))
}

fn encode_relay_envelope(meta: &protocol::RequestMeta, body: &[u8]) -> Vec<u8> {
    let meta_bytes = serde_json::to_vec(meta).expect("meta should serialize");
    let mut payload = Vec::with_capacity(4 + meta_bytes.len() + body.len());
    payload.extend_from_slice(&(meta_bytes.len() as u32).to_be_bytes());
    payload.extend_from_slice(&meta_bytes);
    payload.extend_from_slice(body);
    payload
}

#[tokio::test]
async fn relay_rejects_unsigned_request_even_from_loopback() {
    let request = Request::builder()
        .body(Body::from(encode_relay_envelope(
            &protocol::RequestMeta {
                provider_id: None,
                endpoint_id: None,
                key_id: None,
                method: "GET".to_string(),
                url: "https://example.com/".to_string(),
                headers: HashMap::new(),
                stream: false,
                request_timeout_ms: None,
                stream_first_byte_timeout_ms: None,
                timeout: 30,
                follow_redirects: None,
                http1_only: false,
                transport_profile: None,
            },
            &[],
        )))
        .expect("request should build");
    let response = relay_request(
        Path("node-123".to_string()),
        State(test_app_state()),
        ConnectInfo(SocketAddr::from(([10, 0, 0, 1], 4242))),
        request,
    )
    .await
    .into_response();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        response
            .headers()
            .get(TUNNEL_ERROR_HEADER)
            .and_then(|value| value.to_str().ok()),
        Some("forbidden")
    );
}

#[tokio::test]
async fn relay_rejects_forged_forwarded_gateway_header() {
    let request = Request::builder()
        .header(
            aether_contracts::tunnel::TUNNEL_RELAY_FORWARDED_BY_HEADER,
            "gateway-a",
        )
        .body(Body::from(encode_relay_envelope(
            &protocol::RequestMeta {
                provider_id: None,
                endpoint_id: None,
                key_id: None,
                method: "GET".to_string(),
                url: "https://example.com/".to_string(),
                headers: HashMap::new(),
                stream: false,
                request_timeout_ms: None,
                stream_first_byte_timeout_ms: None,
                timeout: 30,
                follow_redirects: None,
                http1_only: false,
                transport_profile: None,
            },
            &[],
        )))
        .expect("request should build");
    let response = relay_request(
        Path("node-123".to_string()),
        State(test_app_state()),
        ConnectInfo(SocketAddr::from(([10, 0, 0, 1], 4242))),
        request,
    )
    .await
    .into_response();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        response
            .headers()
            .get(TUNNEL_ERROR_HEADER)
            .and_then(|value| value.to_str().ok()),
        Some("forbidden")
    );
}

#[tokio::test]
async fn relay_records_real_traffic_confirmation_for_upgrade_rollout() {
    let mut node = sample_connected_proxy_node("node-123");
    node.proxy_metadata
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
        .expect("proxy metadata should be an object")
        .insert("version".to_string(), json!("1.0.0"));
    let repository = Arc::new(InMemoryProxyNodeRepository::seed(vec![node]));
    let data = Arc::new(
        GatewayDataState::with_proxy_node_repository_for_tests(Arc::clone(&repository))
            .with_system_config_values_for_tests(Vec::<(String, serde_json::Value)>::new())
            .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
    );

    let started = start_proxy_upgrade_rollout(data.as_ref(), "2.0.0".to_string(), 1, 0, None)
        .await
        .expect("rollout should start");
    assert_eq!(started.node_ids, vec!["node-123".to_string()]);

    repository
        .apply_heartbeat(&ProxyNodeHeartbeatMutation {
            node_id: "node-123".to_string(),
            expected_tunnel_generation: None,
            heartbeat_interval: None,
            active_connections: Some(1),
            total_requests_delta: Some(1),
            avg_latency_ms: Some(2.0),
            failed_requests_delta: Some(0),
            dns_failures_delta: Some(0),
            stream_errors_delta: Some(0),
            proxy_metadata: Some(json!({
                "version": "2.0.0",
                "tunnel_security": {
                    "mode": TUNNEL_SECURITY_NON_TLS_REQUIRED,
                    "encryption_key": LOCAL_TUNNEL_TEST_PSK,
                }
            })),
            proxy_version: Some("2.0.0".to_string()),
        })
        .await
        .expect("heartbeat should succeed");

    let observed = start_proxy_upgrade_rollout(data.as_ref(), "2.0.0".to_string(), 1, 0, None)
        .await
        .expect("rollout should observe version confirmation");
    assert!(observed.blocked);
    assert_eq!(observed.pending_node_ids, vec!["node-123".to_string()]);

    let state = test_app_state().with_data(Arc::clone(&data));
    let (proxy_tx, mut proxy_rx) = aether_runtime_base::bounded_queue(8);
    let (proxy_close_tx, _) = watch::channel(false);
    state.hub.register_proxy(Arc::new(
        ProxyConn::new(
            500,
            "node-123".to_string(),
            "Node 123".to_string(),
            proxy_tx,
            proxy_close_tx,
            16,
            2,
        )
        .with_tunnel_generation(LOCAL_TUNNEL_TEST_GENERATION.to_string())
        .with_authenticated_key(LOCAL_TUNNEL_TEST_PSK.to_string()),
    ));

    let meta = protocol::RequestMeta {
        provider_id: None,
        endpoint_id: None,
        key_id: None,
        method: "GET".to_string(),
        url: "https://example.com/health".to_string(),
        headers: HashMap::new(),
        stream: false,
        request_timeout_ms: None,
        stream_first_byte_timeout_ms: None,
        timeout: 30,
        follow_redirects: None,
        http1_only: false,
        transport_profile: None,
    };
    let request = authenticated_request(encode_relay_envelope(&meta, &[])).await;

    let relay_state = state.clone();
    let relay_task = tokio::spawn(async move {
        relay_request(
            Path("node-123".to_string()),
            State(relay_state),
            ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4242))),
            request,
        )
        .await
        .into_response()
    });

    let request_headers = match recv_tunnel_test_frame(&mut proxy_rx, "headers frame").await {
        Message::Binary(data) => data,
        other => panic!("unexpected message: {other:?}"),
    };
    let request_header =
        protocol::FrameHeader::parse(&request_headers).expect("request header frame should parse");
    assert_eq!(request_header.msg_type, protocol::REQUEST_HEADERS);

    let request_body = match recv_tunnel_test_frame(&mut proxy_rx, "body frame").await {
        Message::Binary(data) => data,
        other => panic!("unexpected message: {other:?}"),
    };
    let request_body_header =
        protocol::FrameHeader::parse(&request_body).expect("request body frame should parse");
    assert_eq!(request_body_header.msg_type, protocol::REQUEST_BODY);

    let response_meta = protocol::ResponseMeta {
        status: 200,
        headers: vec![("content-type".to_string(), "text/plain".to_string())],
    };
    let response_payload =
        serde_json::to_vec(&response_meta).expect("response meta should serialize");
    let mut response_headers_frame = protocol::encode_frame(
        request_header.stream_id,
        protocol::RESPONSE_HEADERS,
        0,
        &response_payload,
    );
    state
        .hub
        .handle_proxy_frame(500, &mut response_headers_frame)
        .await;

    let mut response_body_frame = protocol::encode_frame(
        request_header.stream_id,
        protocol::RESPONSE_BODY,
        0,
        Bytes::new().as_ref(),
    );
    state
        .hub
        .handle_proxy_frame(500, &mut response_body_frame)
        .await;
    let mut response_end_frame =
        protocol::encode_frame(request_header.stream_id, protocol::STREAM_END, 0, &[]);
    state
        .hub
        .handle_proxy_frame(500, &mut response_end_frame)
        .await;

    let response = relay_task.await.expect("relay task should complete");
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    assert!(body.is_empty());

    let rollout_entry = data
        .list_system_config_entries()
        .await
        .expect("system config list should succeed")
        .into_iter()
        .find(|entry| entry.key == "proxy_node_upgrade_rollout")
        .expect("rollout entry should exist");
    let tracked_nodes = rollout_entry.value["tracked_nodes"]
        .as_array()
        .expect("tracked nodes should be an array");
    assert_eq!(tracked_nodes.len(), 1);
    assert!(tracked_nodes[0]["version_confirmed_at_unix_secs"].is_u64());
    assert!(tracked_nodes[0]["traffic_confirmed_at_unix_secs"].is_u64());
}

#[tokio::test]
async fn relay_strips_hop_by_hop_and_stale_length_headers_from_proxy_response() {
    let repository = Arc::new(InMemoryProxyNodeRepository::seed(vec![
        sample_connected_proxy_node("node-123"),
    ]));
    let data = Arc::new(
        GatewayDataState::with_proxy_node_repository_for_tests(repository)
            .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
    );
    let state = test_app_state().with_data(data);
    let (proxy_tx, mut proxy_rx) = aether_runtime_base::bounded_queue(8);
    let (proxy_close_tx, _) = watch::channel(false);
    state.hub.register_proxy(Arc::new(
        ProxyConn::new(
            501,
            "node-123".to_string(),
            "Node 123".to_string(),
            proxy_tx,
            proxy_close_tx,
            16,
            2,
        )
        .with_tunnel_generation(LOCAL_TUNNEL_TEST_GENERATION.to_string())
        .with_authenticated_key(LOCAL_TUNNEL_TEST_PSK.to_string()),
    ));

    let meta = protocol::RequestMeta {
        provider_id: None,
        endpoint_id: None,
        key_id: None,
        method: "GET".to_string(),
        url: "https://example.com/headers".to_string(),
        headers: HashMap::new(),
        stream: false,
        request_timeout_ms: None,
        stream_first_byte_timeout_ms: None,
        timeout: 30,
        follow_redirects: None,
        http1_only: false,
        transport_profile: None,
    };
    let request = authenticated_request(encode_relay_envelope(&meta, &[])).await;

    let relay_state = state.clone();
    let relay_task = tokio::spawn(async move {
        relay_request(
            Path("node-123".to_string()),
            State(relay_state),
            ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4242))),
            request,
        )
        .await
        .into_response()
    });

    let request_headers = match recv_tunnel_test_frame(&mut proxy_rx, "headers frame").await {
        Message::Binary(data) => data,
        other => panic!("unexpected message: {other:?}"),
    };
    let request_header =
        protocol::FrameHeader::parse(&request_headers).expect("request header frame should parse");
    assert_eq!(request_header.msg_type, protocol::REQUEST_HEADERS);

    let request_body = match recv_tunnel_test_frame(&mut proxy_rx, "body frame").await {
        Message::Binary(data) => data,
        other => panic!("unexpected message: {other:?}"),
    };
    let request_body_header =
        protocol::FrameHeader::parse(&request_body).expect("request body frame should parse");
    assert_eq!(request_body_header.msg_type, protocol::REQUEST_BODY);

    let response_meta = protocol::ResponseMeta {
        status: 200,
        headers: vec![
            ("content-length".to_string(), "999".to_string()),
            ("transfer-encoding".to_string(), "chunked".to_string()),
            ("connection".to_string(), "keep-alive".to_string()),
            (
                "connection".to_string(),
                "x-hop-private, x-accel-redirect".to_string(),
            ),
            ("x-hop-private".to_string(), "secret".to_string()),
            ("x-accel-redirect".to_string(), "/internal".to_string()),
            ("set-cookie".to_string(), "session=attacker".to_string()),
            (
                "x-aether-future-control".to_string(),
                "attacker".to_string(),
            ),
            ("content-type".to_string(), "text/plain".to_string()),
            (
                "x-proxy-timing".to_string(),
                "{\"mode\":\"tunnel\"}".to_string(),
            ),
        ],
    };
    let response_payload =
        serde_json::to_vec(&response_meta).expect("response meta should serialize");
    let mut response_headers_frame = protocol::encode_frame(
        request_header.stream_id,
        protocol::RESPONSE_HEADERS,
        0,
        &response_payload,
    );
    state
        .hub
        .handle_proxy_frame(501, &mut response_headers_frame)
        .await;

    let mut response_end_frame =
        protocol::encode_frame(request_header.stream_id, protocol::STREAM_END, 0, &[]);
    state
        .hub
        .handle_proxy_frame(501, &mut response_end_frame)
        .await;

    let response = relay_task.await.expect("relay task should complete");
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers().get("content-length").is_none());
    assert!(response.headers().get("transfer-encoding").is_none());
    assert!(response.headers().get("connection").is_none());
    assert!(response.headers().get("x-hop-private").is_none());
    assert!(response.headers().get("x-accel-redirect").is_none());
    assert!(response.headers().get("set-cookie").is_none());
    assert!(response.headers().get("x-aether-future-control").is_none());
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("text/plain")
    );
    assert_eq!(
        response
            .headers()
            .get("x-proxy-timing")
            .and_then(|value| value.to_str().ok()),
        Some("{\"mode\":\"tunnel\"}")
    );
}
