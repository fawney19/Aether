use super::{
    hub::ProxyManagementTokenCredential, management_token_may_connect_proxy_tunnel,
    resolve_proxy_tunnel_security, AppState, ConnConfig, ControlPlaneAuthError, ControlPlaneClient,
    ProxyConn, ProxyTunnelSecurityError, TUNNEL_SECURITY_PROOF_CLOCK_SKEW_SECS,
};
use aether_contracts::tunnel::CURRENT_TUNNEL_PROTOCOL_VERSION;
use aether_contracts::tunnel_security::{
    sign_tunnel_control_plane_request_for_generation,
    sign_tunnel_security_handshake_for_generation, TUNNEL_CONTROL_PLANE_GENERATION_HEADER,
    TUNNEL_CONTROL_PLANE_NODE_ID_HEADER, TUNNEL_CONTROL_PLANE_NONCE_HEADER,
    TUNNEL_CONTROL_PLANE_SIGNATURE_HEADER, TUNNEL_CONTROL_PLANE_TIMESTAMP_HEADER,
    TUNNEL_SECURITY_HEADER, TUNNEL_SECURITY_NON_TLS_REQUIRED, TUNNEL_SECURITY_PROOF_NONCE_HEADER,
    TUNNEL_SECURITY_PROOF_SIGNATURE_HEADER, TUNNEL_SECURITY_PROOF_TIMESTAMP_HEADER,
    TUNNEL_SECURITY_SESSION_HEADER,
};
use aether_data_runtime::repository::management_tokens::{
    CreateManagementTokenRecord, InMemoryManagementTokenRepository, ManagementTokenWriteRepository,
    RegenerateManagementTokenSecret, StoredManagementToken, StoredManagementTokenUserSummary,
    StoredManagementTokenWithUser,
};
use aether_data_runtime::repository::proxy_nodes::{
    InMemoryProxyNodeRepository, ProxyNodeHeartbeatMutation, ProxyNodeReadRepository,
    ProxyNodeRegistrationMutation, ProxyNodeTunnelStatusMutation, ProxyNodeWriteRepository,
    StoredProxyNode,
};
use aether_data_runtime::repository::users::{InMemoryUserReadRepository, StoredUserAuthRecord};
use aether_runtime_base::{bounded_queue, BoundedQueueReceiver};
use axum::extract::ws::Message;
use axum::http::{HeaderMap, HeaderValue};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::watch;

const VALID_PSK: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";
const ROTATED_PSK: &str = "CAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAg=";
const NODE_ID: &str = "node-proof-1";
const SESSION: &str = "0123456789abcdef0123456789abcdef";
const REVOCATION_NODE_ID: &str = "node-revocation-1";
const REVOCATION_TOKEN_ID: &str = "token-revocation-1";
const REVOCATION_USER_ID: &str = "user-revocation-1";
const RAW_MANAGEMENT_TOKEN: &str = "ae-tunnel-revocation-original";
const ROTATED_MANAGEMENT_TOKEN: &str = "ae-tunnel-revocation-rotated";
const TEST_TUNNEL_GENERATION: &str = "test-generation-1";

fn state() -> AppState {
    AppState::new(
        ControlPlaneClient::disabled(),
        ConnConfig {
            ping_interval: Duration::from_secs(15),
            idle_timeout: Duration::ZERO,
            outbound_queue_capacity: 8,
        },
        8,
    )
}

struct RevocationFixture {
    state: AppState,
    data: Arc<crate::data::GatewayDataState>,
    token_repository: Arc<InMemoryManagementTokenRepository>,
    node_repository: Arc<InMemoryProxyNodeRepository>,
}

struct RegisteredTestProxy {
    connection: Arc<ProxyConn>,
    _outbound_rx: BoundedQueueReceiver<Message>,
    close_rx: watch::Receiver<bool>,
}

fn management_token_hash(raw_token: &str) -> String {
    format!("{:x}", Sha256::digest(raw_token.as_bytes()))
}

fn management_token_user_summary() -> StoredManagementTokenUserSummary {
    StoredManagementTokenUserSummary::new(
        REVOCATION_USER_ID.to_string(),
        Some("tunnel-revocation@example.com".to_string()),
        "tunnel_revocation_admin".to_string(),
        "admin".to_string(),
    )
    .expect("management token user summary should build")
}

fn management_token_with_user() -> StoredManagementTokenWithUser {
    let token = StoredManagementToken::new(
        REVOCATION_TOKEN_ID.to_string(),
        REVOCATION_USER_ID.to_string(),
        "tunnel revocation token".to_string(),
    )
    .expect("management token should build")
    .with_permissions(Some(json!(["admin:proxy_nodes:admin"])))
    .with_runtime_fields(None, None, None, 0, true);
    StoredManagementTokenWithUser::new(token, management_token_user_summary())
}

fn management_token_create_record(raw_token: &str) -> CreateManagementTokenRecord {
    CreateManagementTokenRecord {
        id: REVOCATION_TOKEN_ID.to_string(),
        user_id: REVOCATION_USER_ID.to_string(),
        user: management_token_user_summary(),
        token_hash: management_token_hash(raw_token),
        token_prefix: Some("ae-tunnel".to_string()),
        name: "tunnel revocation token".to_string(),
        description: None,
        allowed_ips: None,
        permissions: Some(json!(["admin:proxy_nodes:admin"])),
        expires_at_unix_secs: None,
        is_active: true,
    }
}

fn current_management_token_user() -> StoredUserAuthRecord {
    StoredUserAuthRecord::new(
        REVOCATION_USER_ID.to_string(),
        Some("tunnel-revocation@example.com".to_string()),
        true,
        "tunnel_revocation_admin".to_string(),
        None,
        "admin".to_string(),
        "local".to_string(),
        None,
        None,
        None,
        true,
        false,
        None,
        None,
    )
    .expect("current management token user should build")
}

fn tunnel_node(psk: Option<&str>) -> StoredProxyNode {
    StoredProxyNode::new(
        REVOCATION_NODE_ID.to_string(),
        "revocation test node".to_string(),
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
        1,
    )
    .expect("tunnel node should build")
    .with_runtime_fields(
        None,
        None,
        None,
        None,
        psk.map(|psk| {
            json!({
                "tunnel_security": {
                    "mode": TUNNEL_SECURITY_NON_TLS_REQUIRED,
                    "encryption_key": psk,
                }
            })
        }),
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .with_tunnel_generation(TEST_TUNNEL_GENERATION.to_string())
}

fn revocation_fixture(psk: Option<&str>) -> RevocationFixture {
    let token_repository = Arc::new(InMemoryManagementTokenRepository::seed_with_hashes(
        vec![management_token_with_user()],
        vec![(
            management_token_hash(RAW_MANAGEMENT_TOKEN),
            REVOCATION_TOKEN_ID.to_string(),
        )],
    ));
    let node_repository = Arc::new(InMemoryProxyNodeRepository::seed(vec![tunnel_node(psk)]));
    let data = Arc::new(
        crate::data::GatewayDataState::with_management_token_repository_for_tests(Arc::clone(
            &token_repository,
        ))
        .attach_proxy_node_repository_for_tests(Arc::clone(&node_repository))
        .with_user_reader(Arc::new(InMemoryUserReadRepository::seed_auth_users(vec![
            current_management_token_user(),
        ])))
        .with_encryption_key_for_tests(aether_crypto::DEVELOPMENT_ENCRYPTION_KEY),
    );
    let state = state().with_data(Arc::clone(&data));
    RevocationFixture {
        state,
        data,
        token_repository,
        node_repository,
    }
}

fn register_psk_connection(state: &AppState, psk: &str) -> RegisteredTestProxy {
    let (outbound_tx, outbound_rx) = bounded_queue(8);
    let (close_tx, close_rx) = watch::channel(false);
    let connection = Arc::new(
        ProxyConn::new(
            state.hub.alloc_conn_id(),
            REVOCATION_NODE_ID.to_string(),
            "revocation test node".to_string(),
            outbound_tx,
            close_tx,
            8,
            CURRENT_TUNNEL_PROTOCOL_VERSION,
        )
        .with_tunnel_generation(TEST_TUNNEL_GENERATION.to_string())
        .with_authenticated_key(psk.to_string()),
    );
    state.hub.register_proxy(Arc::clone(&connection));
    RegisteredTestProxy {
        connection,
        _outbound_rx: outbound_rx,
        close_rx,
    }
}

fn register_management_token_connection(state: &AppState, raw_token: &str) -> RegisteredTestProxy {
    let (outbound_tx, outbound_rx) = bounded_queue(8);
    let (close_tx, close_rx) = watch::channel(false);
    let connection = Arc::new(
        ProxyConn::new(
            state.hub.alloc_conn_id(),
            REVOCATION_NODE_ID.to_string(),
            "revocation test node".to_string(),
            outbound_tx,
            close_tx,
            8,
            CURRENT_TUNNEL_PROTOCOL_VERSION,
        )
        .with_tunnel_generation(TEST_TUNNEL_GENERATION.to_string())
        .with_management_token_credential(ProxyManagementTokenCredential {
            verified_token_hash:
                crate::identity::management_token_auth::VerifiedManagementTokenHash::new(
                    management_token_hash(raw_token),
                ),
            token_id: REVOCATION_TOKEN_ID.to_string(),
            user_id: REVOCATION_USER_ID.to_string(),
            remote_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        }),
    );
    state.hub.register_proxy(Arc::clone(&connection));
    RegisteredTestProxy {
        connection,
        _outbound_rx: outbound_rx,
        close_rx,
    }
}

async fn assert_connection_authorized(state: &AppState, proxy: &RegisteredTestProxy) {
    let authorized = state
        .authorized_proxy_connections_for_new_stream(REVOCATION_NODE_ID)
        .await
        .expect("current connection credential should validate")
        .expect("repository-backed validation should return an authorization set");
    assert_eq!(authorized.len(), 1);
    assert!(authorized.contains(&proxy.connection.id));
    assert!(proxy.connection.is_available());
    assert!(!*proxy.close_rx.borrow());
}

async fn assert_connection_revoked(state: &AppState, proxy: &RegisteredTestProxy) {
    let error = state
        .authorized_proxy_connections_for_new_stream(REVOCATION_NODE_ID)
        .await
        .expect_err("revoked connection must not authorize a new logical stream");
    assert_eq!(error, "proxy tunnel credential was revoked");
    assert!(!proxy.connection.is_available());
    assert!(*proxy.close_rx.borrow());
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock")
        .as_secs()
}

fn proof_headers(timestamp: u64, nonce: &str) -> HeaderMap {
    let signature = sign_tunnel_security_handshake_for_generation(
        VALID_PSK,
        NODE_ID,
        TEST_TUNNEL_GENERATION,
        TUNNEL_SECURITY_NON_TLS_REQUIRED,
        SESSION,
        CURRENT_TUNNEL_PROTOCOL_VERSION,
        timestamp,
        nonce,
    )
    .expect("proof should sign");
    let mut headers = HeaderMap::new();
    headers.insert(
        TUNNEL_SECURITY_HEADER,
        HeaderValue::from_static(TUNNEL_SECURITY_NON_TLS_REQUIRED),
    );
    headers.insert(
        TUNNEL_SECURITY_SESSION_HEADER,
        HeaderValue::from_static(SESSION),
    );
    headers.insert(
        TUNNEL_SECURITY_PROOF_TIMESTAMP_HEADER,
        HeaderValue::from_str(&timestamp.to_string()).expect("timestamp header"),
    );
    headers.insert(
        TUNNEL_SECURITY_PROOF_NONCE_HEADER,
        HeaderValue::from_str(nonce).expect("nonce header"),
    );
    headers.insert(
        TUNNEL_SECURITY_PROOF_SIGNATURE_HEADER,
        HeaderValue::from_str(&signature).expect("signature header"),
    );
    headers
}

#[test]
fn proxy_tunnel_security_rejects_missing_registered_psk() {
    assert_eq!(
        resolve_proxy_tunnel_security(
            None,
            Some(TUNNEL_SECURITY_NON_TLS_REQUIRED),
            Some("session-1".to_string()),
        ),
        Err(ProxyTunnelSecurityError::MissingKey)
    );
    assert_eq!(
        resolve_proxy_tunnel_security(None, None, None),
        Err(ProxyTunnelSecurityError::MissingKey)
    );
}

#[test]
fn proxy_tunnel_security_rejects_invalid_registered_psk() {
    assert_eq!(
        resolve_proxy_tunnel_security(
            Some("not-a-valid-32-byte-base64-key".to_string()),
            Some(TUNNEL_SECURITY_NON_TLS_REQUIRED),
            Some("session-1".to_string()),
        ),
        Err(ProxyTunnelSecurityError::InvalidKey)
    );
}

#[test]
fn proxy_tunnel_security_requires_declared_supported_mode() {
    assert_eq!(
        resolve_proxy_tunnel_security(
            Some(VALID_PSK.to_string()),
            None,
            Some("session-1".to_string()),
        ),
        Err(ProxyTunnelSecurityError::MissingMode)
    );
    assert_eq!(
        resolve_proxy_tunnel_security(
            Some(VALID_PSK.to_string()),
            Some("unsupported"),
            Some("session-1".to_string()),
        ),
        Err(ProxyTunnelSecurityError::UnsupportedMode)
    );
}

#[test]
fn proxy_tunnel_security_requires_session() {
    assert_eq!(
        resolve_proxy_tunnel_security(
            Some(VALID_PSK.to_string()),
            Some(TUNNEL_SECURITY_NON_TLS_REQUIRED),
            None,
        ),
        Err(ProxyTunnelSecurityError::MissingSession)
    );
}

#[test]
fn proxy_tunnel_security_accepts_valid_psk_mode_and_session() {
    assert_eq!(
        resolve_proxy_tunnel_security(
            Some(VALID_PSK.to_string()),
            Some(TUNNEL_SECURITY_NON_TLS_REQUIRED),
            Some("session-1".to_string()),
        ),
        Ok((VALID_PSK.to_string(), "session-1".to_string()))
    );
}

#[test]
fn proxy_tunnel_management_fallback_requires_admin_permission() {
    assert!(!management_token_may_connect_proxy_tunnel(&[
        "admin:proxy_nodes:write".to_string(),
    ]));
    assert!(management_token_may_connect_proxy_tunnel(&[
        "admin:proxy_nodes:admin".to_string(),
    ]));
}

#[tokio::test]
async fn proxy_tunnel_security_accepts_valid_proof_once_and_rejects_replay() {
    let state = state();
    let headers = proof_headers(now(), "nonce-valid-proof-0001");

    assert_eq!(
        state
            .authenticate_proxy_tunnel_security(
                &headers,
                NODE_ID,
                TEST_TUNNEL_GENERATION,
                CURRENT_TUNNEL_PROTOCOL_VERSION,
                Some(VALID_PSK.to_string()),
            )
            .await,
        Ok((VALID_PSK.to_string(), SESSION.to_string()))
    );
    assert_eq!(
        state
            .authenticate_proxy_tunnel_security(
                &headers,
                NODE_ID,
                TEST_TUNNEL_GENERATION,
                CURRENT_TUNNEL_PROTOCOL_VERSION,
                Some(VALID_PSK.to_string()),
            )
            .await,
        Err(ProxyTunnelSecurityError::Replay)
    );
}

#[tokio::test]
async fn proxy_tunnel_handshake_fails_closed_without_proxy_node_reader() {
    let state = state();
    state.register_secure_tunnel_key(NODE_ID, VALID_PSK);
    assert_eq!(state.secure_tunnel_key(NODE_ID).as_deref(), Some(VALID_PSK));

    let error = state
        .secure_tunnel_binding_for_handshake(NODE_ID, "attacker-selected-generation")
        .await
        .expect_err("cached PSK must not replace the authoritative node generation");
    assert!(matches!(
        error,
        aether_data_runtime::DataLayerError::InvalidConfiguration(_)
    ));
}

#[tokio::test]
async fn existing_proxy_connection_cannot_open_stream_without_proxy_node_reader() {
    let state = state();
    let proxy = register_psk_connection(&state, VALID_PSK);

    let error = state
        .authorized_proxy_connections_for_new_stream(REVOCATION_NODE_ID)
        .await
        .expect_err("new streams require authoritative credential revalidation");
    assert_eq!(
        error,
        super::control_plane::CONTROL_PLANE_CREDENTIAL_UNAVAILABLE
    );
    assert!(proxy.connection.is_available());
}

#[tokio::test]
async fn proxy_tunnel_security_rejects_tampering_expiry_and_duplicate_headers() {
    let state = state();
    let timestamp = now();
    let headers = proof_headers(timestamp, "nonce-tamper-proof-0001");
    assert_eq!(
        state
            .authenticate_proxy_tunnel_security(
                &headers,
                "node-proof-forged",
                TEST_TUNNEL_GENERATION,
                CURRENT_TUNNEL_PROTOCOL_VERSION,
                Some(VALID_PSK.to_string()),
            )
            .await,
        Err(ProxyTunnelSecurityError::InvalidProof)
    );

    let expired = proof_headers(
        timestamp.saturating_sub(TUNNEL_SECURITY_PROOF_CLOCK_SKEW_SECS + 1),
        "nonce-expired-proof-01",
    );
    assert_eq!(
        state
            .authenticate_proxy_tunnel_security(
                &expired,
                NODE_ID,
                TEST_TUNNEL_GENERATION,
                CURRENT_TUNNEL_PROTOCOL_VERSION,
                Some(VALID_PSK.to_string()),
            )
            .await,
        Err(ProxyTunnelSecurityError::InvalidProof)
    );

    let mut duplicate = proof_headers(timestamp, "nonce-duplicate-proof-1");
    duplicate.append(
        TUNNEL_SECURITY_PROOF_SIGNATURE_HEADER,
        HeaderValue::from_static("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
    );
    assert_eq!(
        state
            .authenticate_proxy_tunnel_security(
                &duplicate,
                NODE_ID,
                TEST_TUNNEL_GENERATION,
                CURRENT_TUNNEL_PROTOCOL_VERSION,
                Some(VALID_PSK.to_string()),
            )
            .await,
        Err(ProxyTunnelSecurityError::MalformedHeader)
    );
}

#[tokio::test]
async fn proxy_tunnel_security_requires_complete_proof_before_nonce_claim() {
    let state = state();
    let mut headers = proof_headers(now(), "nonce-missing-proof-001");
    headers.remove(TUNNEL_SECURITY_PROOF_SIGNATURE_HEADER);

    assert_eq!(
        state
            .authenticate_proxy_tunnel_security(
                &headers,
                NODE_ID,
                TEST_TUNNEL_GENERATION,
                CURRENT_TUNNEL_PROTOCOL_VERSION,
                Some(VALID_PSK.to_string()),
            )
            .await,
        Err(ProxyTunnelSecurityError::MissingProof)
    );
}

#[tokio::test]
async fn control_plane_authentication_fails_closed_without_proxy_node_reader() {
    let state = state();
    state.register_secure_tunnel_key(NODE_ID, VALID_PSK);
    let body = br#"{"node_id":"node-proof-1"}"#;
    let timestamp = now();
    let nonce = "control-plane-no-reader-0001";
    let signature = sign_tunnel_control_plane_request_for_generation(
        VALID_PSK,
        "POST",
        aether_gateway_tunnel::TUNNEL_HEARTBEAT_PATH,
        NODE_ID,
        TEST_TUNNEL_GENERATION,
        timestamp,
        nonce,
        body,
    )
    .expect("control-plane request should sign");
    let mut headers = HeaderMap::new();
    headers.insert(
        TUNNEL_CONTROL_PLANE_NODE_ID_HEADER,
        HeaderValue::from_static(NODE_ID),
    );
    headers.insert(
        TUNNEL_CONTROL_PLANE_GENERATION_HEADER,
        HeaderValue::from_static(TEST_TUNNEL_GENERATION),
    );
    headers.insert(
        TUNNEL_CONTROL_PLANE_TIMESTAMP_HEADER,
        HeaderValue::from_str(&timestamp.to_string()).expect("timestamp header"),
    );
    headers.insert(
        TUNNEL_CONTROL_PLANE_NONCE_HEADER,
        HeaderValue::from_static(nonce),
    );
    headers.insert(
        TUNNEL_CONTROL_PLANE_SIGNATURE_HEADER,
        HeaderValue::from_str(&signature).expect("signature header"),
    );

    let result = state
        .authenticate_control_plane_request(
            &headers,
            "POST",
            aether_gateway_tunnel::TUNNEL_HEARTBEAT_PATH,
            NODE_ID,
            body,
        )
        .await;

    assert_eq!(result, Err(ControlPlaneAuthError::Unavailable));
}

#[tokio::test]
async fn new_stream_revalidation_rejects_rotated_psk_without_local_close() {
    let fixture = revocation_fixture(Some(VALID_PSK));
    let proxy = register_psk_connection(&fixture.state, VALID_PSK);
    assert_connection_authorized(&fixture.state, &proxy).await;

    let node = fixture
        .node_repository
        .find_proxy_node(REVOCATION_NODE_ID)
        .await
        .expect("node lookup should succeed")
        .expect("node should exist");
    let previous = node
        .proxy_metadata
        .expect("validated PSK should remain in protected metadata");
    let replacement = json!({
        "tunnel_security": {
            "mode": TUNNEL_SECURITY_NON_TLS_REQUIRED,
            "encryption_key": ROTATED_PSK,
        }
    });
    assert!(fixture
        .node_repository
        .compare_and_set_proxy_metadata(REVOCATION_NODE_ID, &previous, &replacement)
        .await
        .expect("PSK rotation should succeed"));

    assert_connection_revoked(&fixture.state, &proxy).await;
}

#[tokio::test]
async fn new_stream_revalidation_rejects_deleted_node_without_local_close() {
    let fixture = revocation_fixture(Some(VALID_PSK));
    let proxy = register_psk_connection(&fixture.state, VALID_PSK);
    assert_connection_authorized(&fixture.state, &proxy).await;

    fixture
        .node_repository
        .delete_node(REVOCATION_NODE_ID)
        .await
        .expect("node deletion should succeed")
        .expect("node should exist before deletion");

    assert_connection_revoked(&fixture.state, &proxy).await;
}

#[tokio::test]
async fn same_node_id_recreated_with_same_psk_does_not_rebind_old_connection() {
    let fixture = revocation_fixture(Some(VALID_PSK));
    let proxy = register_psk_connection(&fixture.state, VALID_PSK);
    assert_connection_authorized(&fixture.state, &proxy).await;
    let deleted_generation = proxy.connection.node_generation.clone();

    fixture
        .node_repository
        .delete_node(REVOCATION_NODE_ID)
        .await
        .expect("node deletion should succeed")
        .expect("node should exist before deletion");
    let replacement = fixture
        .node_repository
        .register_node(&ProxyNodeRegistrationMutation {
            node_id: Some(REVOCATION_NODE_ID.to_string()),
            name: "replacement node".to_string(),
            ip: "127.0.0.1".to_string(),
            port: 0,
            region: None,
            heartbeat_interval: 30,
            active_connections: None,
            total_requests: None,
            avg_latency_ms: None,
            hardware_info: None,
            estimated_max_concurrency: None,
            proxy_metadata: Some(json!({
                "tunnel_security": {
                    "mode": TUNNEL_SECURITY_NON_TLS_REQUIRED,
                    "encryption_key": VALID_PSK,
                }
            })),
            proxy_version: None,
            registered_by: None,
            tunnel_mode: true,
        })
        .await
        .expect("same-id replacement node should register");

    assert_eq!(replacement.id, REVOCATION_NODE_ID);
    assert_ne!(replacement.tunnel_generation, deleted_generation);
    assert_connection_revoked(&fixture.state, &proxy).await;

    let stale_heartbeat = fixture
        .node_repository
        .apply_heartbeat(&ProxyNodeHeartbeatMutation {
            node_id: REVOCATION_NODE_ID.to_string(),
            expected_tunnel_generation: Some(deleted_generation.clone()),
            heartbeat_interval: Some(1),
            active_connections: Some(99),
            total_requests_delta: Some(500),
            avg_latency_ms: Some(1.0),
            failed_requests_delta: Some(5),
            dns_failures_delta: Some(4),
            stream_errors_delta: Some(3),
            proxy_metadata: Some(json!({"forged": true})),
            proxy_version: Some("stale".to_string()),
        })
        .await
        .expect("stale heartbeat should be handled without repository failure");
    assert!(stale_heartbeat.is_none());
    let stale_status = fixture
        .node_repository
        .update_tunnel_status(&ProxyNodeTunnelStatusMutation {
            node_id: REVOCATION_NODE_ID.to_string(),
            expected_tunnel_generation: Some(deleted_generation),
            connected: true,
            conn_count: 99,
            detail: Some("stale".to_string()),
            observed_at_unix_secs: Some(now()),
        })
        .await
        .expect("stale status should be handled without repository failure");
    assert!(stale_status.is_none());
    let unchanged = fixture
        .node_repository
        .find_proxy_node(REVOCATION_NODE_ID)
        .await
        .expect("replacement lookup should succeed")
        .expect("replacement should remain");
    assert_eq!(unchanged.tunnel_generation, replacement.tunnel_generation);
    assert_eq!(unchanged.active_connections, 0);
    assert_eq!(unchanged.total_requests, 0);
    assert!(unchanged
        .proxy_metadata
        .as_ref()
        .and_then(|metadata| metadata.get("forged"))
        .is_none());
}

#[tokio::test]
async fn management_token_disable_on_another_gateway_revokes_existing_connection() {
    let fixture = revocation_fixture(None);
    let shared_data = Arc::clone(&fixture.data);
    let gateway_a = fixture.state;
    let gateway_b = state().with_data(shared_data);
    let proxy = register_management_token_connection(&gateway_b, RAW_MANAGEMENT_TOKEN);
    assert_connection_authorized(&gateway_b, &proxy).await;

    let outcome = gateway_a
        .data
        .set_management_token_active(REVOCATION_TOKEN_ID, false)
        .await
        .expect("management token disable should succeed");
    assert!(outcome.is_some());

    // gateway_b never receives an in-process close request. Its next-stream
    // strong read of the shared repository must still observe the revocation.
    assert_connection_revoked(&gateway_b, &proxy).await;
}

#[tokio::test]
async fn new_stream_revalidation_rejects_deleted_management_token() {
    let fixture = revocation_fixture(None);
    let proxy = register_management_token_connection(&fixture.state, RAW_MANAGEMENT_TOKEN);
    assert_connection_authorized(&fixture.state, &proxy).await;

    assert!(fixture
        .token_repository
        .delete_management_token(REVOCATION_TOKEN_ID)
        .await
        .expect("management token deletion should succeed"));

    assert_connection_revoked(&fixture.state, &proxy).await;
}

#[tokio::test]
async fn new_stream_revalidation_rejects_regenerated_management_token_secret() {
    let fixture = revocation_fixture(None);
    let proxy = register_management_token_connection(&fixture.state, RAW_MANAGEMENT_TOKEN);
    assert_connection_authorized(&fixture.state, &proxy).await;

    fixture
        .token_repository
        .regenerate_management_token_secret(&RegenerateManagementTokenSecret {
            token_id: REVOCATION_TOKEN_ID.to_string(),
            token_hash: management_token_hash(ROTATED_MANAGEMENT_TOKEN),
            token_prefix: Some("ae-tunnel-rotated".to_string()),
        })
        .await
        .expect("management token regeneration should succeed")
        .expect("management token should exist");

    assert_connection_revoked(&fixture.state, &proxy).await;
    let rotated_proxy =
        register_management_token_connection(&fixture.state, ROTATED_MANAGEMENT_TOKEN);
    assert_connection_authorized(&fixture.state, &rotated_proxy).await;
}

#[tokio::test]
async fn same_token_id_recreated_with_different_hash_does_not_rebind_old_connection() {
    let fixture = revocation_fixture(None);
    let proxy = register_management_token_connection(&fixture.state, RAW_MANAGEMENT_TOKEN);
    assert_connection_authorized(&fixture.state, &proxy).await;

    assert!(fixture
        .token_repository
        .delete_management_token(REVOCATION_TOKEN_ID)
        .await
        .expect("original management token deletion should succeed"));
    fixture
        .token_repository
        .create_management_token(&management_token_create_record(ROTATED_MANAGEMENT_TOKEN))
        .await
        .expect("same-id replacement management token should be created");

    assert_connection_revoked(&fixture.state, &proxy).await;
    let replacement_proxy =
        register_management_token_connection(&fixture.state, ROTATED_MANAGEMENT_TOKEN);
    assert_connection_authorized(&fixture.state, &replacement_proxy).await;
}
