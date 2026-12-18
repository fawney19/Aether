use super::{
    apply_embedded_tunnel_heartbeat, apply_embedded_tunnel_node_status, build_owner_forward_target,
    build_owner_forward_target_with_policy, build_tunnel_affinity_auth_metadata,
    build_tunnel_owner_relay_url, build_tunnel_probe_meta, current_unix_secs,
    encode_tunnel_relay_envelope, owner_forward_client_for_url, prepare_owner_relay_request_body,
    prepare_owner_relay_request_body_with_limits, resolve_owner_forward_target,
    resolve_tunnel_relay_auth_secret_value, tunnel_attachment_key,
    tunnel_relay_private_host_matches_allowlist, validate_tunnel_relay_transport_url, AppState,
    GatewayDataState, TunnelAttachmentDirectory, TunnelAttachmentRecord,
    MAX_OWNER_FORWARD_DNS_ADDRESSES,
};
use aether_contracts::tunnel::{
    try_decode_tunnel_relay_request_meta, TUNNEL_RELAY_FORWARDED_BY_HEADER,
    TUNNEL_RELAY_OWNER_INSTANCE_HEADER,
};
use aether_data_runtime::repository::proxy_nodes::{
    InMemoryProxyNodeRepository, ProxyNodeReadRepository, StoredProxyNode,
};
use aether_runtime_state::{MemoryRuntimeStateConfig, RuntimeState};
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::routing::{any, post};
use axum::Router;
use serde_json::json;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const RELAY_TEST_SECRET: &str = "relay-test-secret-at-least-32-bytes";
const TEST_TUNNEL_GENERATION: &str = "test-generation-1";

#[test]
fn tunnel_relay_secret_requires_an_independent_32_byte_value() {
    let missing =
        resolve_tunnel_relay_auth_secret_value(None).expect_err("missing relay secret should fail");
    assert!(missing.contains("AETHER_TUNNEL_RELAY_AUTH_SECRET"));

    let short = resolve_tunnel_relay_auth_secret_value(Some(&"x".repeat(31)))
        .expect_err("31-byte relay secret should fail");
    assert!(short.contains("at least 32 bytes"));

    assert_eq!(
        resolve_tunnel_relay_auth_secret_value(Some(&"x".repeat(32)))
            .expect("32-byte relay secret should pass"),
        "x".repeat(32)
    );
}

#[test]
fn tunnel_relay_url_policy_requires_https_except_for_loopback_http() {
    for accepted in [
        "https://gateway.example.com/base",
        "http://localhost:8084",
        "http://localhost.:8084",
        "http://127.0.0.1:8084",
        "http://[::1]:8084",
    ] {
        let url = url::Url::parse(accepted).expect("accepted URL should parse");
        validate_tunnel_relay_transport_url(&url)
            .unwrap_or_else(|error| panic!("{accepted} should be accepted: {error}"));
    }

    for rejected in [
        "http://gateway.example.com",
        "http://10.0.0.2:8084",
        "ftp://gateway.example.com",
        "https://user:password@gateway.example.com",
        "file:///tmp/relay",
    ] {
        let url = url::Url::parse(rejected).expect("rejected URL should still parse");
        assert!(
            validate_tunnel_relay_transport_url(&url).is_err(),
            "{rejected} should be rejected"
        );
    }
}

#[test]
fn tunnel_owner_relay_url_uses_the_validated_base_and_escapes_node_id() {
    assert_eq!(
        build_tunnel_owner_relay_url("https://gateway.example.com/base", "node/a")
            .expect("HTTPS relay URL should build"),
        "https://gateway.example.com/base/api/internal/tunnel/relay/node%2Fa"
    );
    assert!(build_tunnel_owner_relay_url("http://gateway.example.com", "node-1").is_err());
    for invalid_node_id in [
        "", "   ", ".", "..", "%2e", "%2E", "%2e%2e", "%2E%2e", ".%2E", "%2e.",
    ] {
        assert!(
            build_tunnel_owner_relay_url("https://gateway.example.com/base", invalid_node_id)
                .is_err(),
            "reserved or empty node ID {invalid_node_id:?} must not collapse the relay path"
        );
    }
}

#[test]
fn owner_forward_target_deduplicates_addresses_and_preserves_ports() {
    let target = build_owner_forward_target(
        "https",
        "gateway.example.com",
        8443,
        vec![
            "[2001:4860:4860::8888]:8443".parse().unwrap(),
            "8.8.8.8:8443".parse().unwrap(),
            "8.8.8.8:8443".parse().unwrap(),
        ],
    )
    .expect("valid DNS answers should produce a target");
    assert_eq!(target.host, "gateway.example.com");
    assert_eq!(target.port, 8443);
    assert_eq!(target.addresses.len(), 2);
    assert!(!target.literal_host);
}

#[test]
fn owner_forward_target_rejects_empty_or_mismatched_dns_answers() {
    assert!(build_owner_forward_target("https", "gateway.example.com", 443, vec![]).is_err());
    assert!(build_owner_forward_target(
        "https",
        "gateway.example.com",
        443,
        vec!["192.0.2.10:8443".parse().unwrap()],
    )
    .is_err());
}

#[test]
fn owner_forward_target_rejects_an_oversized_dns_answer_set() {
    let addresses = (1..=MAX_OWNER_FORWARD_DNS_ADDRESSES + 1)
        .map(|octet| SocketAddr::from(([192, 0, 2, octet as u8], 443)))
        .collect();
    assert!(build_owner_forward_target("https", "gateway.example.com", 443, addresses).is_err());
}

#[test]
fn owner_forward_target_rejects_non_loopback_http_dns_answers() {
    assert!(build_owner_forward_target(
        "http",
        "localhost",
        8084,
        vec!["192.0.2.10:8084".parse().unwrap()],
    )
    .is_err());
    assert!(build_owner_forward_target(
        "http",
        "localhost",
        8084,
        vec![
            "127.0.0.1:8084".parse().unwrap(),
            "[::1]:8084".parse().unwrap(),
        ],
    )
    .is_ok());

    // Private HTTPS owner deployments require an explicit deployment
    // opt-in; the default path must not be an SSRF primitive.
    assert!(build_owner_forward_target(
        "https",
        "gateway.internal",
        8443,
        vec!["10.0.0.8:8443".parse().unwrap()],
    )
    .is_err());
    assert!(build_owner_forward_target_with_policy(
        "https",
        "gateway.internal",
        8443,
        vec!["10.0.0.8:8443".parse().unwrap()],
        true,
    )
    .is_ok());
}

#[test]
fn private_relay_host_allowlist_matches_exact_dns_names_only() {
    assert!(tunnel_relay_private_host_matches_allowlist(
        "gateway-a.internal.",
        "gateway-a.internal, gateway-b.internal"
    ));
    assert!(tunnel_relay_private_host_matches_allowlist(
        "GATEWAY-B.INTERNAL",
        "gateway-a.internal, gateway-b.internal."
    ));
    assert!(!tunnel_relay_private_host_matches_allowlist(
        "api.gateway-a.internal",
        "gateway-a.internal"
    ));
    assert!(!tunnel_relay_private_host_matches_allowlist(
        "gateway-a.internal.evil.example",
        ".internal"
    ));
}

#[test]
fn owner_forward_target_marks_literal_ipv4_and_ipv6_hosts() {
    let ipv4 = build_owner_forward_target(
        "http",
        "127.0.0.1",
        8084,
        vec!["127.0.0.1:8084".parse().unwrap()],
    )
    .expect("IPv4 literal should be valid");
    let ipv6 = build_owner_forward_target("http", "::1", 8084, vec!["[::1]:8084".parse().unwrap()])
        .expect("IPv6 literal should be valid");
    assert!(ipv4.literal_host);
    assert!(ipv6.literal_host);
}

#[tokio::test]
async fn owner_forward_resolution_recognizes_bracketed_ipv6_literal_url() {
    let target = resolve_owner_forward_target("http://[::1]:8084/api/internal/tunnel/relay/n")
        .await
        .expect("loopback IPv6 owner URL should resolve without DNS");
    assert_eq!(target.host, "::1");
    assert_eq!(target.addresses, vec!["[::1]:8084".parse().unwrap()]);
    assert!(target.literal_host);
}

#[tokio::test]
async fn owner_forward_domain_client_uses_pinned_transport_instead_of_shared_proxy() {
    let owner_app = Router::new().route("/relay", post(|| async { StatusCode::NO_CONTENT }));
    let owner_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("owner listener should bind");
    let owner_port = owner_listener
        .local_addr()
        .expect("owner address should be available")
        .port();
    let owner_server = tokio::spawn(async move {
        axum::serve(owner_listener, owner_app)
            .await
            .expect("owner server should run");
    });

    let proxy_hits = Arc::new(AtomicUsize::new(0));
    let proxy_hits_for_route = Arc::clone(&proxy_hits);
    let proxy_app = Router::new().fallback(any(move || {
        let proxy_hits = Arc::clone(&proxy_hits_for_route);
        async move {
            proxy_hits.fetch_add(1, Ordering::Relaxed);
            StatusCode::BAD_GATEWAY
        }
    }));
    let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("proxy listener should bind");
    let proxy_url = format!(
        "http://{}",
        proxy_listener
            .local_addr()
            .expect("proxy address should be available")
    );
    let proxy_server = tokio::spawn(async move {
        axum::serve(proxy_listener, proxy_app)
            .await
            .expect("proxy server should run");
    });

    let shared_client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(&proxy_url).expect("proxy URL should build"))
        .build()
        .expect("shared client should build");
    let owner_url = format!("http://localhost:{owner_port}/relay");
    let pinned_client = owner_forward_client_for_url(&shared_client, &owner_url)
        .await
        .expect("localhost owner URL should resolve and build a pinned client");
    let response = pinned_client
        .post(&owner_url)
        .send()
        .await
        .expect("pinned owner request should bypass the shared proxy");

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(proxy_hits.load(Ordering::Relaxed), 0);

    owner_server.abort();
    proxy_server.abort();
    let _ = owner_server.await;
    let _ = proxy_server.await;
}

#[test]
fn tunnel_affinity_auth_metadata_is_deterministic_and_binds_identity_and_path() {
    let method = Method::POST;
    let uri: Uri = "/v1/chat/completions?stream=false"
        .parse()
        .expect("URI should parse");
    let mut headers = HeaderMap::new();
    headers.insert(
        crate::api::constants::GATEWAY_HEADER,
        HeaderValue::from_static("rust-phase3b-affinity"),
    );
    headers.insert(
        crate::api::constants::TUNNEL_AFFINITY_FORWARDED_BY_HEADER,
        HeaderValue::from_static("gateway-a"),
    );
    headers.insert(
        crate::api::constants::TUNNEL_AFFINITY_OWNER_INSTANCE_HEADER,
        HeaderValue::from_static("gateway-b"),
    );
    headers.insert(
        crate::api::constants::TUNNEL_AFFINITY_NODE_ID_HEADER,
        HeaderValue::from_static("node-1"),
    );
    headers.insert(
        crate::api::constants::TRUSTED_AUTH_USER_ID_HEADER,
        HeaderValue::from_static("user-1"),
    );

    let first = build_tunnel_affinity_auth_metadata(&method, &uri, &headers)
        .expect("metadata should build");
    let second = build_tunnel_affinity_auth_metadata(&method, &uri, &headers)
        .expect("metadata should be deterministic");
    assert_eq!(first, second);

    let other_uri: Uri = "/v1/responses".parse().expect("URI should parse");
    assert_ne!(
        first,
        build_tunnel_affinity_auth_metadata(&method, &other_uri, &headers)
            .expect("metadata should build")
    );
    headers.insert(
        crate::api::constants::TRUSTED_AUTH_USER_ID_HEADER,
        HeaderValue::from_static("user-2"),
    );
    assert_ne!(
        first,
        build_tunnel_affinity_auth_metadata(&method, &uri, &headers)
            .expect("metadata should build")
    );
}

fn sample_proxy_node(node_id: &str) -> StoredProxyNode {
    StoredProxyNode::new(
        node_id.to_string(),
        format!("proxy-{node_id}"),
        "127.0.0.1".to_string(),
        0,
        false,
        "offline".to_string(),
        30,
        0,
        0,
        0,
        0,
        0,
        true,
        false,
        7,
    )
    .expect("node should build")
    .with_runtime_fields(
        Some("test".to_string()),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        Some(json!({
            "allowed_ports": [443],
            "upgrade_to": "1.2.3",
        })),
        Some(1_700_000_000),
        Some(1_700_000_001),
    )
    .with_tunnel_generation(TEST_TUNNEL_GENERATION.to_string())
}

#[test]
fn routed_tunnel_probe_builds_a_valid_owner_relay_envelope() {
    let meta = build_tunnel_probe_meta("https://probe.example/health", 7);
    let envelope = encode_tunnel_relay_envelope(&meta).expect("probe should encode");
    let (decoded, body_offset) = try_decode_tunnel_relay_request_meta(&envelope)
        .expect("probe envelope should decode")
        .expect("probe envelope should contain complete metadata");

    assert_eq!(decoded.method, "GET");
    assert_eq!(decoded.url, "https://probe.example/health");
    assert_eq!(decoded.timeout, 7);
    assert_eq!(body_offset, envelope.len());
}

#[tokio::test]
async fn routed_tunnel_probe_forwards_to_the_attachment_owner() {
    let captured = Arc::new(Mutex::new(None::<(HeaderMap, Bytes)>));
    let captured_for_route = Arc::clone(&captured);
    let app = Router::new().route(
        "/api/internal/tunnel/relay/{node_id}",
        post(move |headers: HeaderMap, body: Bytes| {
            let captured = Arc::clone(&captured_for_route);
            async move {
                *captured.lock().expect("capture lock") = Some((headers, body));
                StatusCode::NO_CONTENT
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("owner listener should bind");
    let owner_base_url = format!("http://{}", listener.local_addr().expect("owner address"));
    let server = tokio::spawn(async move {
        axum::serve(listener, app)
            .await
            .expect("owner server should run");
    });

    let owner = TunnelAttachmentRecord {
        gateway_instance_id: "gateway-b".to_string(),
        relay_base_url: owner_base_url,
        tunnel_generation: TEST_TUNNEL_GENERATION.to_string(),
        conn_count: 1,
        observed_at_unix_secs: current_unix_secs(),
    };
    let repository = Arc::new(InMemoryProxyNodeRepository::seed(vec![sample_proxy_node(
        "node-remote",
    )]));
    let data = GatewayDataState::with_proxy_node_repository_for_tests(repository)
        .with_system_config_values_for_tests(vec![(
            tunnel_attachment_key("node-remote"),
            serde_json::to_value(owner).expect("owner record should serialize"),
        )]);
    let state = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(data)
        .with_tunnel_identity_and_relay_secret_for_tests(
            "gateway-a",
            Some("https://gateway-a.internal"),
            RELAY_TEST_SECRET,
        );

    let status = state
        .tunnel
        .probe_node_url_routed(&state, "node-remote", "https://probe.example/health", 5)
        .await
        .expect("remote owner probe should succeed");
    assert_eq!(status, StatusCode::NO_CONTENT.as_u16());

    let (headers, body) = captured
        .lock()
        .expect("capture lock")
        .take()
        .expect("owner should receive the probe");
    assert_eq!(
        headers
            .get(TUNNEL_RELAY_FORWARDED_BY_HEADER)
            .and_then(|value| value.to_str().ok()),
        Some("gateway-a")
    );
    assert_eq!(
        headers
            .get(TUNNEL_RELAY_OWNER_INSTANCE_HEADER)
            .and_then(|value| value.to_str().ok()),
        Some("gateway-b")
    );
    assert_eq!(
        headers
            .get(super::TUNNEL_RELAY_ROLLOUT_PROBE_HEADER)
            .and_then(|value| value.to_str().ok()),
        Some(super::TUNNEL_RELAY_ROLLOUT_PROBE_VALUE)
    );
    let (meta, body_offset) = try_decode_tunnel_relay_request_meta(&body)
        .expect("owner probe envelope should decode")
        .expect("owner probe metadata should be complete");
    assert_eq!(meta.url, "https://probe.example/health");
    assert_eq!(body_offset, body.len());

    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn owner_relay_body_preparation_rejects_invalid_metadata() {
    let mut envelope = Vec::new();
    envelope.extend_from_slice(&1u32.to_be_bytes());
    envelope.push(b'{');

    let error = prepare_owner_relay_request_body(Body::from(envelope))
        .await
        .err()
        .expect("invalid metadata should fail");

    assert!(error.contains("invalid relay metadata"));
}

#[tokio::test]
async fn owner_relay_body_preparation_hashes_a_large_body_in_one_chunk() {
    let meta = build_tunnel_probe_meta("https://probe.example/health", 7);
    let body = vec![b'x'; aether_contracts::tunnel::MAX_TUNNEL_RELAY_META_LEN + 1024];
    let envelope = {
        let metadata = serde_json::to_vec(&meta).expect("metadata should encode");
        let mut envelope = Vec::with_capacity(4 + metadata.len() + body.len());
        envelope.extend_from_slice(&(metadata.len() as u32).to_be_bytes());
        envelope.extend_from_slice(&metadata);
        envelope.extend_from_slice(&body);
        envelope
    };

    let spool = prepare_owner_relay_request_body(Body::from(envelope))
        .await
        .expect("single-chunk relay body should prepare");
    assert_eq!(spool.payload_digest().body_len(), body.len() as u64);
    assert!(spool.payload_digest().matches_body(&body));
}

#[tokio::test]
async fn owner_relay_body_preparation_rejects_envelope_above_hard_limit() {
    let meta = build_tunnel_probe_meta("https://probe.example/health", 7);
    let envelope = encode_tunnel_relay_envelope(&meta).expect("metadata should encode");
    let limit = envelope.len() as u64;
    let oversized = envelope
        .into_iter()
        .chain(std::iter::once(b'x'))
        .collect::<Vec<_>>();
    let error = prepare_owner_relay_request_body_with_limits(
        Body::from(oversized),
        limit,
        Duration::from_secs(1),
    )
    .await
    .err()
    .expect("oversized relay envelope should fail");
    assert!(error.contains("tunnel relay body exceeds"));
}

#[tokio::test]
async fn owner_relay_body_preparation_times_out_slow_body_streams() {
    let meta = build_tunnel_probe_meta("https://probe.example/health", 7);
    let envelope = encode_tunnel_relay_envelope(&meta).expect("metadata should encode");
    let body = Body::from_stream(async_stream::stream! {
        tokio::time::sleep(Duration::from_millis(50)).await;
        yield Ok::<Bytes, io::Error>(Bytes::from(envelope));
    });
    let error =
        prepare_owner_relay_request_body_with_limits(body, 1024 * 1024, Duration::from_millis(10))
            .await
            .err()
            .expect("slow relay body should time out");
    assert!(error.contains("tunnel relay body read timed out"));
}

#[tokio::test]
async fn embedded_tunnel_heartbeat_updates_proxy_node_repository() {
    let repository = Arc::new(InMemoryProxyNodeRepository::seed(vec![sample_proxy_node(
        "node-123",
    )]));
    let data = GatewayDataState::with_proxy_node_repository_for_tests(Arc::clone(&repository));

    let ack = apply_embedded_tunnel_heartbeat(
        &data,
        &RuntimeState::memory(MemoryRuntimeStateConfig::default()),
        "node-123",
        TEST_TUNNEL_GENERATION,
        br#"{
                "node_id": "node-123",
                "heartbeat_session_id": "session-1",
                "heartbeat_id": 42,
                "heartbeat_interval": 45,
                "active_connections": 5,
                "total_requests": 9,
                "avg_latency_ms": 12.5,
                "failed_requests": 1,
                "dns_failures": 2,
                "stream_errors": 3,
                "proxy_metadata": {"arch": "arm64"},
                "proxy_version": "2.0.0"
            }"#,
    )
    .await
    .expect("heartbeat should succeed");

    let payload: serde_json::Value =
        serde_json::from_slice(&ack).expect("ack payload should parse");
    assert_eq!(payload["heartbeat_id"], 42);
    assert_eq!(payload["config_version"], 7);
    assert_eq!(payload["upgrade_to"], "1.2.3");
    assert_eq!(payload["remote_config"]["allowed_ports"][0], 443);

    let node = repository
        .find_proxy_node("node-123")
        .await
        .expect("lookup should succeed")
        .expect("node should exist");
    assert_eq!(node.status, "online");
    assert_eq!(node.tunnel_connected, true);
    assert_eq!(node.heartbeat_interval, 45);
    assert_eq!(node.active_connections, 5);
    assert_eq!(node.total_requests, 9);
    assert_eq!(node.failed_requests, 1);
    assert_eq!(node.dns_failures, 2);
    assert_eq!(node.stream_errors, 3);
    assert_eq!(
        node.proxy_metadata
            .as_ref()
            .and_then(|value| value.get("version"))
            .and_then(serde_json::Value::as_str),
        Some("2.0.0")
    );
}

#[tokio::test]
async fn embedded_tunnel_heartbeat_replay_does_not_repeat_counter_deltas() {
    let repository = Arc::new(InMemoryProxyNodeRepository::seed(vec![sample_proxy_node(
        "node-replay",
    )]));
    let data = GatewayDataState::with_proxy_node_repository_for_tests(Arc::clone(&repository));
    let runtime_state = RuntimeState::memory(MemoryRuntimeStateConfig::default());
    let heartbeat = br#"{
            "node_id": "node-replay",
            "heartbeat_session_id": "session-replay",
            "heartbeat_id": 7,
            "total_requests": 9,
            "failed_requests": 1,
            "dns_failures": 2,
            "stream_errors": 3
        }"#;

    for _ in 0..2 {
        let ack = apply_embedded_tunnel_heartbeat(
            &data,
            &runtime_state,
            "node-replay",
            TEST_TUNNEL_GENERATION,
            heartbeat,
        )
        .await
        .expect("original and replayed heartbeat should both receive an ACK");
        let ack: serde_json::Value =
            serde_json::from_slice(&ack).expect("ack payload should parse");
        assert_eq!(ack["heartbeat_id"], 7);
    }

    let node = repository
        .find_proxy_node("node-replay")
        .await
        .expect("lookup should succeed")
        .expect("node should exist");
    assert_eq!(node.total_requests, 9);
    assert_eq!(node.failed_requests, 1);
    assert_eq!(node.dns_failures, 2);
    assert_eq!(node.stream_errors, 3);
}

#[tokio::test]
async fn embedded_tunnel_heartbeat_rejects_missing_heartbeat_id() {
    let repository = Arc::new(InMemoryProxyNodeRepository::seed(vec![sample_proxy_node(
        "node-123",
    )]));
    let data = GatewayDataState::with_proxy_node_repository_for_tests(Arc::clone(&repository));

    let error = apply_embedded_tunnel_heartbeat(
        &data,
        &RuntimeState::memory(MemoryRuntimeStateConfig::default()),
        "node-123",
        TEST_TUNNEL_GENERATION,
        br#"{
                "node_id": "node-123",
                "heartbeat_session_id": "session-1",
                "heartbeat_interval": 45,
                "active_connections": 5
            }"#,
    )
    .await
    .expect_err("heartbeat without heartbeat_id should fail");

    assert_eq!(error, "invalid heartbeat payload");
}

#[tokio::test]
async fn embedded_tunnel_heartbeat_rejects_a_different_authenticated_node() {
    let repository = Arc::new(InMemoryProxyNodeRepository::seed(vec![sample_proxy_node(
        "victim-node",
    )]));
    let data = GatewayDataState::with_proxy_node_repository_for_tests(Arc::clone(&repository));

    let error = apply_embedded_tunnel_heartbeat(
        &data,
        &RuntimeState::memory(MemoryRuntimeStateConfig::default()),
        "attacker-node",
        TEST_TUNNEL_GENERATION,
        br#"{
                "node_id": "victim-node",
                "heartbeat_session_id": "session-1",
                "heartbeat_id": 43,
                "active_connections": 99,
                "total_requests": 500,
                "proxy_metadata": {
                    "tunnel_security": {
                        "mode": "disabled",
                        "encryption_key": "attacker-controlled"
                    }
                }
            }"#,
    )
    .await
    .expect_err("cross-node heartbeat must fail");

    assert_eq!(
        error,
        "heartbeat node_id does not match authenticated tunnel node"
    );
    let node = repository
        .find_proxy_node("victim-node")
        .await
        .expect("lookup should succeed")
        .expect("victim should still exist");
    assert_eq!(node.active_connections, 0);
    assert_eq!(node.total_requests, 0);
}

#[tokio::test]
async fn embedded_tunnel_node_status_updates_proxy_node_repository() {
    let repository = Arc::new(InMemoryProxyNodeRepository::seed(vec![sample_proxy_node(
        "node-123",
    )]));
    let data = GatewayDataState::with_proxy_node_repository_for_tests(Arc::clone(&repository));

    apply_embedded_tunnel_node_status(
        &data,
        "node-123",
        TEST_TUNNEL_GENERATION,
        true,
        4,
        Some(1_800_000_123),
    )
    .await
    .expect("node status should succeed");

    let node = repository
        .find_proxy_node("node-123")
        .await
        .expect("lookup should succeed")
        .expect("node should exist");
    assert_eq!(node.status, "online");
    assert_eq!(node.tunnel_connected, true);
    assert_eq!(node.tunnel_connected_at_unix_secs, Some(1_800_000_123));
}

#[tokio::test]
async fn tunnel_attachment_directory_syncs_and_clears_attachment_records() {
    tokio::time::timeout(Duration::from_secs(5), async {
        let repository = Arc::new(InMemoryProxyNodeRepository::seed(vec![sample_proxy_node(
            "node-123",
        )]));
        let data = GatewayDataState::with_proxy_node_repository_for_tests(repository)
            .with_system_config_values_for_tests(vec![]);
        let directory = TunnelAttachmentDirectory::for_tests(
            "gateway-a",
            Some("http://gateway-a.internal"),
            90,
        );
        let observed_at_unix_secs = current_unix_secs();

        directory
            .sync_node_status(
                &data,
                "node-123",
                TEST_TUNNEL_GENERATION,
                true,
                2,
                observed_at_unix_secs,
            )
            .await
            .expect("attachment should sync");
        let record = directory
            .lookup_owner(&data, "node-123")
            .await
            .expect("lookup should succeed")
            .expect("attachment should exist");
        assert_eq!(record.gateway_instance_id, "gateway-a");
        assert_eq!(record.relay_base_url, "http://gateway-a.internal");
        assert_eq!(record.conn_count, 2);
        assert_eq!(record.observed_at_unix_secs, observed_at_unix_secs);

        directory
            .sync_node_status(
                &data,
                "node-123",
                TEST_TUNNEL_GENERATION,
                false,
                0,
                observed_at_unix_secs.saturating_add(1),
            )
            .await
            .expect("attachment should clear");
        assert!(directory
            .lookup_owner(&data, "node-123")
            .await
            .expect("lookup should succeed")
            .is_none());
    })
    .await
    .expect("attachment directory scenario should complete before timeout");
}

#[tokio::test]
async fn stale_gateway_disconnect_cannot_delete_new_attachment_owner() {
    tokio::time::timeout(Duration::from_secs(5), async {
        let repository = Arc::new(InMemoryProxyNodeRepository::seed(vec![sample_proxy_node(
            "node-123",
        )]));
        let data = Arc::new(
            GatewayDataState::with_proxy_node_repository_for_tests(repository)
                .with_system_config_values_for_tests(Vec::<(String, serde_json::Value)>::new()),
        );
        let runtime = Arc::new(RuntimeState::memory(MemoryRuntimeStateConfig::default()));
        let gateway_a = TunnelAttachmentDirectory::for_tests(
            "gateway-a",
            Some("http://gateway-a.internal"),
            90,
        )
        .with_runtime_state(Arc::clone(&runtime));
        let gateway_b = TunnelAttachmentDirectory::for_tests(
            "gateway-b",
            Some("http://gateway-b.internal"),
            90,
        )
        .with_runtime_state(runtime);
        let observed_at_unix_secs = current_unix_secs();

        gateway_a
            .sync_node_status(
                data.as_ref(),
                "node-123",
                TEST_TUNNEL_GENERATION,
                true,
                1,
                observed_at_unix_secs,
            )
            .await
            .expect("gateway A should publish attachment");
        gateway_b
            .sync_node_status(
                data.as_ref(),
                "node-123",
                TEST_TUNNEL_GENERATION,
                true,
                1,
                observed_at_unix_secs.saturating_add(1),
            )
            .await
            .expect("gateway B should publish replacement attachment");
        gateway_a
            .sync_node_status(
                data.as_ref(),
                "node-123",
                TEST_TUNNEL_GENERATION,
                false,
                0,
                observed_at_unix_secs.saturating_add(2),
            )
            .await
            .expect("stale gateway disconnect should be harmless");

        let record = gateway_b
            .lookup_owner(data.as_ref(), "node-123")
            .await
            .expect("attachment lookup should succeed")
            .expect("new owner attachment should remain");
        assert_eq!(record.gateway_instance_id, "gateway-b");
    })
    .await
    .expect("stale disconnect scenario should complete before timeout");
}

#[tokio::test]
async fn tunnel_attachment_directory_ignores_expired_attachment_records() {
    let stale = TunnelAttachmentRecord {
        gateway_instance_id: "gateway-b".to_string(),
        relay_base_url: "http://gateway-b.internal".to_string(),
        tunnel_generation: "test-generation-stale".to_string(),
        conn_count: 1,
        observed_at_unix_secs: current_unix_secs().saturating_sub(120),
    };
    let data = GatewayDataState::disabled().with_system_config_values_for_tests(vec![(
        tunnel_attachment_key("node-123"),
        serde_json::to_value(&stale).expect("record should serialize"),
    )]);
    let directory =
        TunnelAttachmentDirectory::for_tests("gateway-a", Some("http://gateway-a.internal"), 30);

    assert!(directory
        .lookup_owner(&data, "node-123")
        .await
        .expect("lookup should succeed")
        .is_none());
}
