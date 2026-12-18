use super::{AppState, ConnConfig, ControlPlaneClient, RelayAuthError};
use aether_contracts::tunnel::{
    sign_tunnel_relay_request, tunnel_relay_payload_digest, TUNNEL_RELAY_AUTH_NONCE_HEADER,
    TUNNEL_RELAY_AUTH_PAYLOAD_HEADER, TUNNEL_RELAY_AUTH_SENDER_HEADER,
    TUNNEL_RELAY_AUTH_SIGNATURE_HEADER, TUNNEL_RELAY_AUTH_TIMESTAMP_HEADER,
    TUNNEL_RELAY_OWNER_INSTANCE_HEADER,
};
use axum::http::{HeaderMap, HeaderValue};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SECRET: &[u8] = b"relay-auth-test-secret-at-least-32-bytes";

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
    .with_relay_auth(
        "gateway-b",
        Some(SECRET.to_vec()),
        std::sync::Arc::new(aether_runtime_state::RuntimeState::memory(
            aether_runtime_state::MemoryRuntimeStateConfig::default(),
        )),
    )
}

fn signed_headers(
    owner: &str,
    node_id: &str,
    metadata: &[u8],
    body: &[u8],
    timestamp: u64,
    nonce: &str,
) -> HeaderMap {
    let sender = "gateway-a";
    let payload_digest = tunnel_relay_payload_digest(metadata, body);
    let signature = sign_tunnel_relay_request(
        SECRET,
        sender,
        owner,
        node_id,
        "",
        false,
        timestamp,
        nonce,
        &payload_digest,
    );
    let mut headers = HeaderMap::new();
    headers.insert(
        TUNNEL_RELAY_AUTH_SENDER_HEADER,
        HeaderValue::from_static(sender),
    );
    headers.insert(
        TUNNEL_RELAY_OWNER_INSTANCE_HEADER,
        HeaderValue::from_str(owner).expect("owner header"),
    );
    headers.insert(
        TUNNEL_RELAY_AUTH_TIMESTAMP_HEADER,
        HeaderValue::from_str(&timestamp.to_string()).expect("timestamp header"),
    );
    headers.insert(
        TUNNEL_RELAY_AUTH_NONCE_HEADER,
        HeaderValue::from_str(nonce).expect("nonce header"),
    );
    headers.insert(
        TUNNEL_RELAY_AUTH_PAYLOAD_HEADER,
        HeaderValue::from_str(&payload_digest.encode_header_value()).expect("payload header"),
    );
    headers.insert(
        TUNNEL_RELAY_AUTH_SIGNATURE_HEADER,
        HeaderValue::from_str(&signature).expect("signature header"),
    );
    headers
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock")
        .as_secs()
}

#[tokio::test]
async fn accepts_valid_relay_authentication_once() {
    let state = state();
    let metadata = b"metadata-envelope";
    let body = b"request-body";
    let headers = signed_headers("gateway-b", "node-1", metadata, body, now(), "nonce-valid");

    assert_eq!(
        state
            .authenticate_relay_request(
                &headers,
                "node-1",
                &tunnel_relay_payload_digest(metadata, body),
                true,
            )
            .await,
        Ok(())
    );
}

#[tokio::test]
async fn rejects_metadata_tampering_and_owner_mismatch() {
    let state = state();
    let headers = signed_headers(
        "gateway-b",
        "node-1",
        b"metadata",
        b"body",
        now(),
        "nonce-tamper",
    );
    assert_eq!(
        state
            .authenticate_relay_request(
                &headers,
                "node-1",
                &tunnel_relay_payload_digest(b"tampered", b"body"),
                true,
            )
            .await,
        Err(RelayAuthError::Invalid)
    );

    let headers = signed_headers(
        "gateway-other",
        "node-1",
        b"metadata",
        b"body",
        now(),
        "nonce-owner",
    );
    assert_eq!(
        state
            .authenticate_relay_request(
                &headers,
                "node-1",
                &tunnel_relay_payload_digest(b"metadata", b"body"),
                true,
            )
            .await,
        Err(RelayAuthError::Invalid)
    );
}

#[tokio::test]
async fn payload_tampering_does_not_consume_a_valid_nonce() {
    let state = state();
    let metadata = b"metadata";
    let body = b"original-body";
    let headers = signed_headers(
        "gateway-b",
        "node-1",
        metadata,
        body,
        now(),
        "nonce-body-preserve",
    );

    assert_eq!(
        state
            .authenticate_relay_request(
                &headers,
                "node-1",
                &tunnel_relay_payload_digest(metadata, b"tampered-body"),
                true,
            )
            .await,
        Err(RelayAuthError::Invalid)
    );
    assert_eq!(
        state
            .authenticate_relay_request(
                &headers,
                "node-1",
                &tunnel_relay_payload_digest(metadata, body),
                true,
            )
            .await,
        Ok(())
    );
}

#[tokio::test]
async fn rejects_replay_and_expired_timestamp() {
    let state = state();
    let payload_digest = tunnel_relay_payload_digest(b"metadata", b"body");
    let headers = signed_headers(
        "gateway-b",
        "node-1",
        b"metadata",
        b"body",
        now(),
        "nonce-replay",
    );
    assert_eq!(
        state
            .authenticate_relay_request(&headers, "node-1", &payload_digest, true)
            .await,
        Ok(())
    );
    assert_eq!(
        state
            .authenticate_relay_request(&headers, "node-1", &payload_digest, true)
            .await,
        Err(RelayAuthError::Invalid)
    );

    let expired = now().saturating_sub(super::RELAY_AUTH_CLOCK_SKEW_SECS + 1);
    let headers = signed_headers(
        "gateway-b",
        "node-1",
        b"metadata",
        b"body",
        expired,
        "nonce-expired",
    );
    assert_eq!(
        state
            .authenticate_relay_request(&headers, "node-1", &payload_digest, true)
            .await,
        Err(RelayAuthError::Invalid)
    );
}

#[tokio::test]
async fn rejects_pending_relay_auth_that_expires_before_commit() {
    let state = state();
    let metadata = b"metadata";
    let body = b"body";
    let nonce = "nonce-expired-before-commit";
    let headers = signed_headers("gateway-b", "node-1", metadata, body, now(), nonce);
    let mut pending = state
        .authenticate_relay_request_headers(&headers, "node-1", true)
        .await
        .expect("fresh signature headers should authenticate");
    pending.expires_at_unix_secs = now().saturating_sub(1);

    assert_eq!(
        state.commit_relay_auth(&pending).await,
        Err(RelayAuthError::Invalid)
    );

    let fresh_headers = signed_headers("gateway-b", "node-1", metadata, body, now(), nonce);
    assert_eq!(
        state
            .authenticate_relay_request(
                &fresh_headers,
                "node-1",
                &tunnel_relay_payload_digest(metadata, body),
                true,
            )
            .await,
        Ok(()),
        "an expired pending request must not consume the nonce"
    );
}
