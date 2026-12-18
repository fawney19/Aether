mod body;
mod control_plane;
mod hub;
mod local_relay;
pub mod protocol;
mod proxy_conn;

use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use aether_gateway_tunnel::{
    resolve_proxy_max_streams, resolve_proxy_node_name, resolve_proxy_protocol_version,
};
use aether_runtime_base::{
    hold_admission_permit_until, prometheus_response, service_up_sample, AdmissionPermit,
    ConcurrencyError, ConcurrencyGate, ConcurrencySnapshot, MetricKind, MetricLabel, MetricSample,
};
use aether_runtime_state::{
    MemoryRuntimeStateConfig, RuntimeSemaphore, RuntimeSemaphoreError, RuntimeSemaphoreSnapshot,
    RuntimeState,
};
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{ConnectInfo, State};
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Json};
use axum::routing::{get, post};
use axum::Router;
use dashmap::DashMap;
use sha2::{Digest as _, Sha256};
use tracing::warn;

use crate::api::middleware;
use crate::data::GatewayDataState;
use crate::error::{redact_error_debug, redact_error_detail};

pub use control_plane::ControlPlaneClient;
pub use hub::{ConnConfig, HubRouter, LocalBodyEvent, ProxyConn};
pub use local_relay::relay_request;
pub(crate) use local_relay::{open_direct_relay_stream, DirectRelayResponse};

const RELAY_AUTH_CLOCK_SKEW_SECS: u64 = 60;
const MAX_RELAY_AUTH_ID_LEN: usize = 200;
const MAX_RELAY_AUTH_NONCE_LEN: usize = 128;
const TUNNEL_SECURITY_PROOF_CLOCK_SKEW_SECS: u64 = 60;
const MAX_TUNNEL_SECURITY_NODE_ID_LEN: usize = 200;
const MAX_TUNNEL_SECURITY_SESSION_LEN: usize = 128;
const MAX_TUNNEL_SECURITY_PROOF_NONCE_LEN: usize = 128;
const MAX_TUNNEL_SECURITY_PROOF_SIGNATURE_LEN: usize = 128;
const CONTROL_PLANE_AUTH_CLOCK_SKEW_SECS: u64 = 60;
const MAX_CONTROL_PLANE_AUTH_NODE_ID_LEN: usize = 200;
const MAX_CONTROL_PLANE_AUTH_NONCE_LEN: usize = 128;
const MAX_CONTROL_PLANE_AUTH_SIGNATURE_LEN: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RelayAuthError {
    Unavailable,
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ControlPlaneAuthError {
    Unavailable,
    Invalid,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RelayRequestAuthenticated;

pub(crate) struct PendingRelayAuth {
    pub(crate) payload_digest: aether_contracts::tunnel::TunnelRelayPayloadDigest,
    nonce: String,
    sender: String,
    expires_at_unix_secs: u64,
}

#[derive(Clone)]
pub struct AppState {
    pub hub: Arc<HubRouter>,
    pub proxy_conn_cfg: ConnConfig,
    pub max_streams: usize,
    data: Arc<GatewayDataState>,
    request_gate: Option<Arc<ConcurrencyGate>>,
    distributed_request_gate: Option<Arc<RuntimeSemaphore>>,
    secure_tunnel_keys: Arc<DashMap<String, String>>,
    relay_instance_id: Arc<str>,
    relay_auth_secret: Option<Arc<[u8]>>,
    relay_auth_runtime_state: Arc<RuntimeState>,
}

#[derive(Debug)]
enum RequestAdmissionError {
    Local(ConcurrencyError),
    Distributed(RuntimeSemaphoreError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProxyTunnelSecurityError {
    MissingKey,
    InvalidKey,
    MissingMode,
    UnsupportedMode,
    MissingSession,
    MissingProof,
    MalformedHeader,
    InvalidProof,
    Replay,
    MissingAuthorization,
    InvalidAuthorization,
    ManagementTokenUnavailable,
    Unavailable,
}

impl ProxyTunnelSecurityError {
    fn status_code(self) -> axum::http::StatusCode {
        match self {
            Self::MissingKey
            | Self::MissingMode
            | Self::MissingSession
            | Self::MissingProof
            | Self::InvalidProof
            | Self::Replay
            | Self::MissingAuthorization
            | Self::InvalidAuthorization => axum::http::StatusCode::UNAUTHORIZED,
            Self::UnsupportedMode | Self::MalformedHeader => axum::http::StatusCode::BAD_REQUEST,
            Self::InvalidKey | Self::ManagementTokenUnavailable | Self::Unavailable => {
                axum::http::StatusCode::SERVICE_UNAVAILABLE
            }
        }
    }
}

impl AppState {
    pub fn new(
        control_plane: ControlPlaneClient,
        proxy_conn_cfg: ConnConfig,
        max_streams: usize,
    ) -> Self {
        Self {
            hub: HubRouter::new(control_plane),
            proxy_conn_cfg,
            max_streams,
            data: Arc::new(GatewayDataState::disabled()),
            request_gate: None,
            distributed_request_gate: None,
            secure_tunnel_keys: Arc::new(DashMap::new()),
            relay_instance_id: Arc::from("standalone"),
            relay_auth_secret: None,
            relay_auth_runtime_state: Arc::new(RuntimeState::memory(
                MemoryRuntimeStateConfig::default(),
            )),
        }
    }

    pub fn with_relay_auth(
        mut self,
        instance_id: impl Into<String>,
        secret: Option<impl Into<Vec<u8>>>,
        runtime_state: Arc<RuntimeState>,
    ) -> Self {
        self.relay_instance_id = Arc::from(instance_id.into());
        self.relay_auth_secret = secret
            .map(Into::into)
            .filter(|value: &Vec<u8>| value.len() >= 32)
            .map(Arc::from);
        self.relay_auth_runtime_state = runtime_state;
        self
    }

    async fn claim_relay_auth_nonce(
        &self,
        nonce: &str,
        sender: &str,
        now_unix_secs: u64,
        expires_at_unix_secs: u64,
    ) -> Result<bool, RelayAuthError> {
        let ttl = std::time::Duration::from_secs(
            expires_at_unix_secs
                .saturating_sub(now_unix_secs)
                .saturating_add(1)
                .max(1),
        );
        self.relay_auth_runtime_state
            .kv_set_if_absent(
                &format!("tunnel:relay:auth:nonce:{nonce}"),
                sender.to_string(),
                ttl,
            )
            .await
            .map_err(|_| RelayAuthError::Unavailable)
    }

    pub(crate) async fn authenticate_relay_request_headers(
        &self,
        headers: &HeaderMap,
        node_id: &str,
        require_local_owner: bool,
    ) -> Result<PendingRelayAuth, RelayAuthError> {
        let secret = self
            .relay_auth_secret
            .as_deref()
            .ok_or(RelayAuthError::Unavailable)?;
        let sender = relay_auth_header(
            headers,
            aether_contracts::tunnel::TUNNEL_RELAY_AUTH_SENDER_HEADER,
            MAX_RELAY_AUTH_ID_LEN,
        )?;
        let owner = relay_auth_header(
            headers,
            aether_contracts::tunnel::TUNNEL_RELAY_OWNER_INSTANCE_HEADER,
            MAX_RELAY_AUTH_ID_LEN,
        )?;
        if require_local_owner && owner != self.relay_instance_id.as_ref() {
            return Err(RelayAuthError::Invalid);
        }
        let nonce = relay_auth_header(
            headers,
            aether_contracts::tunnel::TUNNEL_RELAY_AUTH_NONCE_HEADER,
            MAX_RELAY_AUTH_NONCE_LEN,
        )?;
        if !nonce
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(RelayAuthError::Invalid);
        }
        let signature = relay_auth_header(
            headers,
            aether_contracts::tunnel::TUNNEL_RELAY_AUTH_SIGNATURE_HEADER,
            128,
        )?;
        let payload_digest = relay_auth_header(
            headers,
            aether_contracts::tunnel::TUNNEL_RELAY_AUTH_PAYLOAD_HEADER,
            96,
        )?;
        let payload_digest =
            aether_contracts::tunnel::TunnelRelayPayloadDigest::decode_header_value(payload_digest)
                .ok_or(RelayAuthError::Invalid)?;
        let timestamp = relay_auth_header(
            headers,
            aether_contracts::tunnel::TUNNEL_RELAY_AUTH_TIMESTAMP_HEADER,
            20,
        )?
        .parse::<u64>()
        .map_err(|_| RelayAuthError::Invalid)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map_err(|_| RelayAuthError::Unavailable)?
            .as_secs();
        if now.abs_diff(timestamp) > RELAY_AUTH_CLOCK_SKEW_SECS {
            return Err(RelayAuthError::Invalid);
        }

        let forwarded_by = relay_auth_optional_header(
            headers,
            aether_contracts::tunnel::TUNNEL_RELAY_FORWARDED_BY_HEADER,
            MAX_RELAY_AUTH_ID_LEN,
        )?
        .unwrap_or_default();
        if !forwarded_by.is_empty() && forwarded_by != sender {
            return Err(RelayAuthError::Invalid);
        }
        let rollout_probe = match relay_auth_optional_header(
            headers,
            crate::infrastructure::tunnel::TUNNEL_RELAY_ROLLOUT_PROBE_HEADER,
            1,
        )? {
            Some(crate::infrastructure::tunnel::TUNNEL_RELAY_ROLLOUT_PROBE_VALUE) => true,
            Some(_) => return Err(RelayAuthError::Invalid),
            None => false,
        };
        if rollout_probe && forwarded_by.is_empty() {
            return Err(RelayAuthError::Invalid);
        }
        if !aether_contracts::tunnel::verify_tunnel_relay_request_signature(
            secret,
            sender,
            owner,
            node_id,
            forwarded_by,
            rollout_probe,
            timestamp,
            nonce,
            &payload_digest,
            signature,
        ) {
            return Err(RelayAuthError::Invalid);
        }
        Ok(PendingRelayAuth {
            payload_digest,
            nonce: nonce.to_string(),
            sender: sender.to_string(),
            expires_at_unix_secs: timestamp.saturating_add(RELAY_AUTH_CLOCK_SKEW_SECS),
        })
    }

    pub(crate) async fn commit_relay_auth(
        &self,
        pending: &PendingRelayAuth,
    ) -> Result<(), RelayAuthError> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map_err(|_| RelayAuthError::Unavailable)?
            .as_secs();
        if now > pending.expires_at_unix_secs {
            return Err(RelayAuthError::Invalid);
        }
        if !self
            .claim_relay_auth_nonce(
                &pending.nonce,
                &pending.sender,
                now,
                pending.expires_at_unix_secs,
            )
            .await?
        {
            return Err(RelayAuthError::Invalid);
        }
        Ok(())
    }

    pub(crate) async fn authenticate_relay_request(
        &self,
        headers: &HeaderMap,
        node_id: &str,
        payload_digest: &aether_contracts::tunnel::TunnelRelayPayloadDigest,
        require_local_owner: bool,
    ) -> Result<(), RelayAuthError> {
        let pending = self
            .authenticate_relay_request_headers(headers, node_id, require_local_owner)
            .await?;
        if pending.payload_digest != *payload_digest {
            return Err(RelayAuthError::Invalid);
        }
        self.commit_relay_auth(&pending).await
    }

    pub(crate) fn register_secure_tunnel_key(
        &self,
        node_id: impl Into<String>,
        key: impl Into<String>,
    ) {
        self.secure_tunnel_keys.insert(node_id.into(), key.into());
    }

    pub(crate) fn secure_tunnel_key(&self, node_id: &str) -> Option<String> {
        self.secure_tunnel_keys
            .get(node_id)
            .map(|entry| entry.value().clone())
    }

    async fn secure_tunnel_binding_for_node(
        &self,
        node_id: &str,
    ) -> Result<Option<(String, String)>, aether_data_runtime::DataLayerError> {
        if !self.data.has_proxy_node_reader() {
            return Ok(None);
        }
        let binding =
            crate::state::decrypt_or_migrate_proxy_tunnel_psk_binding(self.data.as_ref(), node_id)
                .await?;
        if let Some(binding) = binding.as_ref() {
            self.register_secure_tunnel_key(node_id.to_string(), binding.key.clone());
        } else {
            self.secure_tunnel_keys.remove(node_id);
        }
        Ok(binding.map(|binding| (binding.key, binding.tunnel_generation)))
    }

    async fn secure_tunnel_binding_for_handshake(
        &self,
        node_id: &str,
        _requested_generation: &str,
    ) -> Result<Option<(String, String)>, aether_data_runtime::DataLayerError> {
        if !self.data.has_proxy_node_reader() {
            return Err(aether_data_runtime::DataLayerError::InvalidConfiguration(
                "proxy node reader is unavailable for tunnel authentication".to_string(),
            ));
        }
        self.secure_tunnel_binding_for_node(node_id).await
    }

    async fn authenticate_proxy_tunnel_management_token(
        &self,
        headers: &HeaderMap,
        node_id: &str,
        remote_ip: IpAddr,
    ) -> Result<(hub::ProxyManagementTokenCredential, String), ProxyTunnelSecurityError> {
        let authenticated = crate::identity::management_token_auth::authenticate_management_token(
            self.data.as_ref(),
            headers,
            remote_ip,
        )
        .await
        .map_err(|error| match error {
            crate::identity::management_token_auth::ManagementTokenAuthError::Missing => {
                ProxyTunnelSecurityError::MissingAuthorization
            }
            crate::identity::management_token_auth::ManagementTokenAuthError::Invalid => {
                ProxyTunnelSecurityError::InvalidAuthorization
            }
            crate::identity::management_token_auth::ManagementTokenAuthError::Unavailable => {
                ProxyTunnelSecurityError::ManagementTokenUnavailable
            }
        })?;
        if !crate::identity::roles::can_write_admin_console(&authenticated.user.role) {
            return Err(ProxyTunnelSecurityError::InvalidAuthorization);
        }

        let Some(node) = self
            .data
            .find_proxy_node(node_id)
            .await
            .map_err(|_| ProxyTunnelSecurityError::ManagementTokenUnavailable)?
        else {
            return Err(ProxyTunnelSecurityError::InvalidAuthorization);
        };
        if !node.tunnel_mode {
            return Err(ProxyTunnelSecurityError::InvalidAuthorization);
        }

        if !management_token_may_connect_proxy_tunnel(&authenticated.permissions) {
            return Err(ProxyTunnelSecurityError::InvalidAuthorization);
        }

        if let Err(error) = self
            .data
            .record_management_token_usage(&authenticated.token.id, Some(&remote_ip.to_string()))
            .await
        {
            warn!(
                token_id = %authenticated.token.id,
                error = %error,
                "failed to record proxy tunnel management token usage"
            );
        }
        Ok((
            hub::ProxyManagementTokenCredential {
                verified_token_hash: authenticated.verified_token_hash,
                token_id: authenticated.token.id,
                user_id: authenticated.user.id,
                remote_ip,
            },
            node.tunnel_generation,
        ))
    }

    async fn authorized_proxy_connections_for_new_stream(
        &self,
        node_id: &str,
    ) -> Result<Option<HashSet<u64>>, String> {
        if !self.data.has_proxy_node_reader() {
            return Err(control_plane::CONTROL_PLANE_CREDENTIAL_UNAVAILABLE.to_string());
        }

        let connections = self
            .hub
            .proxy_connections_for_node(node_id)
            .into_iter()
            .filter(|connection| connection.is_available())
            .collect::<Vec<_>>();
        if connections.is_empty() {
            return Ok(Some(HashSet::new()));
        }

        let mut authorized = HashSet::new();
        let mut validation_unavailable = false;
        for connection in connections {
            match validate_proxy_connection_credential(self.data.as_ref(), &connection).await {
                Ok(()) => {
                    authorized.insert(connection.id);
                }
                Err(error) if error == control_plane::CONTROL_PLANE_CREDENTIAL_UNAVAILABLE => {
                    validation_unavailable = true;
                }
                Err(_) => {
                    warn!(
                        node_id = %node_id,
                        conn_id = connection.id,
                        "closing proxy connection after credential revocation"
                    );
                    self.hub.request_close_proxy(connection.id);
                }
            }
        }

        // Keep the node existence/mode read after credential validation. If a node is
        // deleted while a token lookup is in flight, that lookup must not authorize a
        // stream against the deleted node.
        let node = self
            .data
            .find_proxy_node(node_id)
            .await
            .map_err(|_| "proxy tunnel credential validation unavailable".to_string())?;
        if !node.is_some_and(|node| node.id == node_id && node.tunnel_mode) {
            self.hub.request_close_proxies_for_node(node_id);
            return Err("proxy tunnel credential was revoked".to_string());
        }

        if !authorized.is_empty() {
            return Ok(Some(authorized));
        }
        if validation_unavailable {
            return Err("proxy tunnel credential validation unavailable".to_string());
        }
        Err("proxy tunnel credential was revoked".to_string())
    }

    pub(crate) async fn open_authorized_local_stream(
        &self,
        node_id: &str,
        meta: &protocol::RequestMeta,
    ) -> Result<Arc<hub::LocalStream>, String> {
        let authorized = self
            .authorized_proxy_connections_for_new_stream(node_id)
            .await?;
        self.hub
            .open_local_stream_with_authorized_connections(node_id, meta, authorized.as_ref())
            .await
    }

    async fn authenticate_proxy_tunnel_security(
        &self,
        headers: &HeaderMap,
        node_id: &str,
        tunnel_generation: &str,
        protocol_version: u8,
        stored_security_key: Option<String>,
    ) -> Result<(String, String), ProxyTunnelSecurityError> {
        let tunnel_security = required_proxy_tunnel_header(
            headers,
            aether_contracts::tunnel_security::TUNNEL_SECURITY_HEADER,
            32,
            ProxyTunnelSecurityError::MissingMode,
        )?;
        let security_session = required_proxy_tunnel_header(
            headers,
            aether_contracts::tunnel_security::TUNNEL_SECURITY_SESSION_HEADER,
            MAX_TUNNEL_SECURITY_SESSION_LEN,
            ProxyTunnelSecurityError::MissingSession,
        )?;
        if !valid_proxy_tunnel_token(security_session, 16) {
            return Err(ProxyTunnelSecurityError::MalformedHeader);
        }
        let (security_key, security_session) = resolve_proxy_tunnel_security(
            stored_security_key,
            Some(tunnel_security),
            Some(security_session.to_string()),
        )?;

        let timestamp = required_proxy_tunnel_header(
            headers,
            aether_contracts::tunnel_security::TUNNEL_SECURITY_PROOF_TIMESTAMP_HEADER,
            20,
            ProxyTunnelSecurityError::MissingProof,
        )?;
        if !timestamp.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(ProxyTunnelSecurityError::MalformedHeader);
        }
        let timestamp = timestamp
            .parse::<u64>()
            .map_err(|_| ProxyTunnelSecurityError::MalformedHeader)?;
        let nonce = required_proxy_tunnel_header(
            headers,
            aether_contracts::tunnel_security::TUNNEL_SECURITY_PROOF_NONCE_HEADER,
            MAX_TUNNEL_SECURITY_PROOF_NONCE_LEN,
            ProxyTunnelSecurityError::MissingProof,
        )?;
        if !valid_proxy_tunnel_token(nonce, 16) {
            return Err(ProxyTunnelSecurityError::MalformedHeader);
        }
        let signature = required_proxy_tunnel_header(
            headers,
            aether_contracts::tunnel_security::TUNNEL_SECURITY_PROOF_SIGNATURE_HEADER,
            MAX_TUNNEL_SECURITY_PROOF_SIGNATURE_LEN,
            ProxyTunnelSecurityError::MissingProof,
        )?;
        if signature.len() != 43
            || !signature
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(ProxyTunnelSecurityError::MalformedHeader);
        }

        let now = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map_err(|_| ProxyTunnelSecurityError::Unavailable)?
            .as_secs();
        if now.abs_diff(timestamp) > TUNNEL_SECURITY_PROOF_CLOCK_SKEW_SECS {
            return Err(ProxyTunnelSecurityError::InvalidProof);
        }
        if !aether_contracts::tunnel_security::verify_tunnel_security_handshake_for_generation(
            &security_key,
            node_id,
            tunnel_generation,
            tunnel_security,
            &security_session,
            protocol_version,
            timestamp,
            nonce,
            signature,
        ) {
            return Err(ProxyTunnelSecurityError::InvalidProof);
        }

        let ttl = std::time::Duration::from_secs(
            timestamp
                .saturating_add(TUNNEL_SECURITY_PROOF_CLOCK_SKEW_SECS)
                .saturating_sub(now)
                .saturating_add(1)
                .max(1),
        );
        let claimed = self
            .relay_auth_runtime_state
            .kv_set_if_absent(
                &format!("tunnel:security:proof:nonce:{node_id}:{tunnel_generation}:{nonce}"),
                security_session.clone(),
                ttl,
            )
            .await
            .map_err(|_| ProxyTunnelSecurityError::Unavailable)?;
        if !claimed {
            return Err(ProxyTunnelSecurityError::Replay);
        }
        Ok((security_key, security_session))
    }

    pub(crate) async fn authenticate_control_plane_request(
        &self,
        headers: &HeaderMap,
        method: &str,
        path: &str,
        payload_node_id: &str,
        body: &[u8],
    ) -> Result<String, ControlPlaneAuthError> {
        if !self.data.has_proxy_node_reader() {
            return Err(ControlPlaneAuthError::Unavailable);
        }
        let authenticated_node_id = control_plane_auth_header(
            headers,
            aether_contracts::tunnel_security::TUNNEL_CONTROL_PLANE_NODE_ID_HEADER,
            MAX_CONTROL_PLANE_AUTH_NODE_ID_LEN,
        )?;
        if authenticated_node_id != payload_node_id {
            return Err(ControlPlaneAuthError::Invalid);
        }
        let authenticated_generation = control_plane_auth_header(
            headers,
            aether_contracts::tunnel_security::TUNNEL_CONTROL_PLANE_GENERATION_HEADER,
            128,
        )?;
        if !valid_proxy_tunnel_token(authenticated_generation, 1) {
            return Err(ControlPlaneAuthError::Invalid);
        }
        let timestamp = control_plane_auth_header(
            headers,
            aether_contracts::tunnel_security::TUNNEL_CONTROL_PLANE_TIMESTAMP_HEADER,
            20,
        )?
        .parse::<u64>()
        .map_err(|_| ControlPlaneAuthError::Invalid)?;
        let nonce = control_plane_auth_header(
            headers,
            aether_contracts::tunnel_security::TUNNEL_CONTROL_PLANE_NONCE_HEADER,
            MAX_CONTROL_PLANE_AUTH_NONCE_LEN,
        )?;
        if nonce.len() < 16
            || !nonce
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(ControlPlaneAuthError::Invalid);
        }
        let signature = control_plane_auth_header(
            headers,
            aether_contracts::tunnel_security::TUNNEL_CONTROL_PLANE_SIGNATURE_HEADER,
            MAX_CONTROL_PLANE_AUTH_SIGNATURE_LEN,
        )?;
        if signature.len() != 43
            || !signature
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(ControlPlaneAuthError::Invalid);
        }

        let now = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map_err(|_| ControlPlaneAuthError::Unavailable)?
            .as_secs();
        if now.abs_diff(timestamp) > CONTROL_PLANE_AUTH_CLOCK_SKEW_SECS {
            return Err(ControlPlaneAuthError::Invalid);
        }
        let (security_key, current_generation) = self
            .secure_tunnel_binding_for_node(payload_node_id)
            .await
            .map_err(|_| ControlPlaneAuthError::Unavailable)?
            .ok_or(ControlPlaneAuthError::Invalid)?;
        if current_generation != authenticated_generation {
            return Err(ControlPlaneAuthError::Invalid);
        }
        if !aether_contracts::tunnel_security::verify_tunnel_control_plane_request_for_generation(
            &security_key,
            method,
            path,
            authenticated_node_id,
            authenticated_generation,
            timestamp,
            nonce,
            body,
            signature,
        ) {
            return Err(ControlPlaneAuthError::Invalid);
        }

        let ttl = std::time::Duration::from_secs(
            timestamp
                .saturating_add(CONTROL_PLANE_AUTH_CLOCK_SKEW_SECS)
                .saturating_sub(now)
                .saturating_add(1)
                .max(1),
        );
        let node_digest = Sha256::digest(
            format!("{authenticated_node_id}\0{authenticated_generation}").as_bytes(),
        );
        let claimed = self
            .relay_auth_runtime_state
            .kv_set_if_absent(
                &format!("tunnel:control-plane:auth:nonce:{node_digest:x}:{nonce}"),
                timestamp.to_string(),
                ttl,
            )
            .await
            .map_err(|_| ControlPlaneAuthError::Unavailable)?;
        if !claimed {
            return Err(ControlPlaneAuthError::Invalid);
        }
        Ok(current_generation)
    }

    pub(crate) fn with_data(mut self, data: Arc<GatewayDataState>) -> Self {
        self.data = data;
        self
    }

    pub fn with_request_concurrency_limit(mut self, limit: Option<usize>) -> Self {
        self.request_gate = limit
            .filter(|limit| *limit > 0)
            .map(|limit| Arc::new(ConcurrencyGate::new("tunnel_requests", limit)));
        self
    }

    pub fn with_distributed_request_gate(mut self, gate: RuntimeSemaphore) -> Self {
        self.distributed_request_gate = Some(Arc::new(gate));
        self
    }

    fn request_concurrency_snapshot(&self) -> Option<ConcurrencySnapshot> {
        self.request_gate.as_ref().map(|gate| gate.snapshot())
    }

    async fn distributed_request_concurrency_snapshot(
        &self,
    ) -> Result<Option<RuntimeSemaphoreSnapshot>, RuntimeSemaphoreError> {
        match self.distributed_request_gate.as_ref() {
            Some(gate) => gate.snapshot().await.map(Some),
            None => Ok(None),
        }
    }

    async fn metric_samples(&self) -> Vec<MetricSample> {
        let mut samples = vec![service_up_sample("aether-tunnel-standalone")];
        if let Some(snapshot) = self.request_concurrency_snapshot() {
            samples.extend(snapshot.to_metric_samples("tunnel_requests"));
        }
        if let Some(gate) = self.distributed_request_gate.as_ref() {
            match gate.snapshot().await {
                Ok(snapshot) => {
                    samples.extend(snapshot.to_metric_samples("tunnel_requests_distributed"));
                }
                Err(_) => samples.push(
                    MetricSample::new(
                        "concurrency_unavailable",
                        "Whether the distributed concurrency gate is currently unavailable.",
                        MetricKind::Gauge,
                        1,
                    )
                    .with_labels(vec![MetricLabel::new(
                        "gate",
                        "tunnel_requests_distributed",
                    )]),
                ),
            }
        }
        samples.extend(self.hub.stats().to_metric_samples());
        samples
    }

    async fn try_acquire_request_permit(
        &self,
    ) -> Result<Option<AdmissionPermit>, RequestAdmissionError> {
        let local = self
            .request_gate
            .as_ref()
            .map(|gate| gate.try_acquire())
            .transpose()
            .map_err(RequestAdmissionError::Local)?;
        let distributed = match self.distributed_request_gate.as_ref() {
            Some(gate) => Some(
                gate.try_acquire()
                    .await
                    .map_err(RequestAdmissionError::Distributed)?,
            ),
            None => None,
        };
        Ok(AdmissionPermit::from_parts(local, distributed))
    }
}

fn management_token_may_connect_proxy_tunnel(permissions: &[String]) -> bool {
    permissions
        .iter()
        .any(|permission| permission == "admin:proxy_nodes:admin")
}

fn relay_auth_header<'a>(
    headers: &'a HeaderMap,
    name: &str,
    max_len: usize,
) -> Result<&'a str, RelayAuthError> {
    let mut values = headers.get_all(name).iter();
    let value = values.next().ok_or(RelayAuthError::Invalid)?;
    if values.next().is_some() {
        return Err(RelayAuthError::Invalid);
    }
    let value = value.to_str().map_err(|_| RelayAuthError::Invalid)?;
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > max_len || trimmed != value {
        return Err(RelayAuthError::Invalid);
    }
    Ok(trimmed)
}

fn control_plane_auth_header<'a>(
    headers: &'a HeaderMap,
    name: &str,
    max_len: usize,
) -> Result<&'a str, ControlPlaneAuthError> {
    let mut values = headers.get_all(name).iter();
    let value = values.next().ok_or(ControlPlaneAuthError::Invalid)?;
    if values.next().is_some() {
        return Err(ControlPlaneAuthError::Invalid);
    }
    let value = value.to_str().map_err(|_| ControlPlaneAuthError::Invalid)?;
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > max_len || trimmed != value {
        return Err(ControlPlaneAuthError::Invalid);
    }
    Ok(trimmed)
}

fn relay_auth_optional_header<'a>(
    headers: &'a HeaderMap,
    name: &str,
    max_len: usize,
) -> Result<Option<&'a str>, RelayAuthError> {
    let mut values = headers.get_all(name).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(RelayAuthError::Invalid);
    }
    let value = value.to_str().map_err(|_| RelayAuthError::Invalid)?;
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > max_len || trimmed != value {
        return Err(RelayAuthError::Invalid);
    }
    Ok(Some(trimmed))
}

fn required_proxy_tunnel_header<'a>(
    headers: &'a HeaderMap,
    name: &str,
    max_len: usize,
    missing_error: ProxyTunnelSecurityError,
) -> Result<&'a str, ProxyTunnelSecurityError> {
    let mut values = headers.get_all(name).iter();
    let value = values.next().ok_or(missing_error)?;
    if values.next().is_some() {
        return Err(ProxyTunnelSecurityError::MalformedHeader);
    }
    let value = value
        .to_str()
        .map_err(|_| ProxyTunnelSecurityError::MalformedHeader)?;
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > max_len || trimmed != value {
        return Err(ProxyTunnelSecurityError::MalformedHeader);
    }
    Ok(trimmed)
}

fn valid_proxy_tunnel_token(value: &str, min_len: usize) -> bool {
    value.len() >= min_len
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn constant_time_secret_eq(left: &str, right: &str) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.as_bytes()
        .iter()
        .zip(right.as_bytes())
        .fold(0u8, |difference, (left, right)| difference | (left ^ right))
        == 0
}

pub(crate) async fn validate_proxy_connection_credential(
    data: &GatewayDataState,
    connection: &hub::ProxyConn,
) -> Result<(), &'static str> {
    if !data.has_proxy_node_reader() {
        return Err(control_plane::CONTROL_PLANE_CREDENTIAL_UNAVAILABLE);
    }
    let node = data
        .find_proxy_node(&connection.node_id)
        .await
        .map_err(|_| control_plane::CONTROL_PLANE_CREDENTIAL_UNAVAILABLE)?;
    let Some(node) = node.filter(|node| node.id == connection.node_id && node.tunnel_mode) else {
        return Err(control_plane::CONTROL_PLANE_CREDENTIAL_REVOKED);
    };
    if connection.node_generation.is_empty() || connection.node_generation != node.tunnel_generation
    {
        return Err(control_plane::CONTROL_PLANE_CREDENTIAL_REVOKED);
    }

    match connection.credential_binding() {
        Some(hub::ProxyCredentialBinding::Psk(authenticated_key)) => {
            let current_key = crate::state::decrypt_or_migrate_proxy_tunnel_psk(data, &node.id)
                .await
                .map_err(|_| control_plane::CONTROL_PLANE_CREDENTIAL_UNAVAILABLE)?;
            if current_key
                .as_deref()
                .is_some_and(|current| constant_time_secret_eq(current, &authenticated_key))
            {
                Ok(())
            } else {
                Err(control_plane::CONTROL_PLANE_CREDENTIAL_REVOKED)
            }
        }
        Some(hub::ProxyCredentialBinding::ManagementToken(credential)) => {
            let authenticated =
                crate::identity::management_token_auth::authenticate_management_token_hash(
                    data,
                    &credential.verified_token_hash,
                    credential.remote_ip,
                )
                .await
                .map_err(|error| {
                    match error {
                crate::identity::management_token_auth::ManagementTokenAuthError::Unavailable => {
                    control_plane::CONTROL_PLANE_CREDENTIAL_UNAVAILABLE
                }
                crate::identity::management_token_auth::ManagementTokenAuthError::Invalid
                | crate::identity::management_token_auth::ManagementTokenAuthError::Missing => {
                    control_plane::CONTROL_PLANE_CREDENTIAL_REVOKED
                }
            }
                })?;
            if authenticated.token.id == credential.token_id
                && authenticated.token.user_id == credential.user_id
                && authenticated.user.id == credential.user_id
                && crate::identity::roles::can_write_admin_console(&authenticated.user.role)
                && management_token_may_connect_proxy_tunnel(&authenticated.permissions)
            {
                Ok(())
            } else {
                Err(control_plane::CONTROL_PLANE_CREDENTIAL_REVOKED)
            }
        }
        None => Err(control_plane::CONTROL_PLANE_CREDENTIAL_REVOKED),
    }
}

fn resolve_proxy_tunnel_security(
    stored_security_key: Option<String>,
    tunnel_security: Option<&str>,
    security_session: Option<String>,
) -> Result<(String, String), ProxyTunnelSecurityError> {
    let key = stored_security_key.ok_or(ProxyTunnelSecurityError::MissingKey)?;
    aether_contracts::tunnel_security::decode_psk(&key)
        .map_err(|_| ProxyTunnelSecurityError::InvalidKey)?;

    match tunnel_security {
        Some(aether_contracts::tunnel_security::TUNNEL_SECURITY_NON_TLS_REQUIRED) => {}
        Some(_) => return Err(ProxyTunnelSecurityError::UnsupportedMode),
        None => return Err(ProxyTunnelSecurityError::MissingMode),
    }

    let session = security_session.ok_or(ProxyTunnelSecurityError::MissingSession)?;
    Ok((key, session))
}

#[cfg(test)]
mod relay_auth_tests;

#[cfg(test)]
mod proxy_tunnel_security_tests;

pub fn build_router_with_state(state: AppState) -> Router {
    middleware::apply_cf_header_stripping(
        Router::new()
            .route("/health", get(health))
            .route("/metrics", get(metrics))
            .route("/stats", get(stats))
            .route("/api/internal/proxy-tunnel", get(ws_proxy))
            .route(
                "/api/internal/tunnel/relay/{node_id}",
                post(local_relay::relay_request),
            )
            .with_state(state),
    )
}

async fn health(State(state): State<AppState>) -> impl IntoResponse {
    let request_concurrency = state.request_concurrency_snapshot().map(|snapshot| {
        serde_json::json!({
            "limit": snapshot.limit,
            "in_flight": snapshot.in_flight,
            "available_permits": snapshot.available_permits,
            "high_watermark": snapshot.high_watermark,
            "rejected": snapshot.rejected,
        })
    });
    let distributed_request_concurrency = state
        .distributed_request_concurrency_snapshot()
        .await
        .ok()
        .flatten()
        .map(|snapshot| {
            serde_json::json!({
                "limit": snapshot.limit,
                "in_flight": snapshot.in_flight,
                "available_permits": snapshot.available_permits,
                "high_watermark": snapshot.high_watermark,
                "rejected": snapshot.rejected,
            })
        });
    Json(serde_json::json!({
        "status": "ok",
        "request_concurrency": request_concurrency,
        "distributed_request_concurrency": distributed_request_concurrency,
    }))
}

async fn stats(State(state): State<AppState>) -> impl IntoResponse {
    Json(state.hub.stats())
}

async fn metrics(State(state): State<AppState>) -> impl IntoResponse {
    prometheus_response(&state.metric_samples().await)
}

pub async fn ws_proxy(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    ConnectInfo(remote_addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let node_id = match required_proxy_tunnel_header(
        &headers,
        "x-node-id",
        MAX_TUNNEL_SECURITY_NODE_ID_LEN,
        ProxyTunnelSecurityError::MalformedHeader,
    ) {
        Ok(node_id) if valid_proxy_tunnel_token(node_id, 1) => node_id.to_string(),
        _ => {
            warn!("proxy connection rejected: invalid X-Node-ID header");
            return axum::http::StatusCode::BAD_REQUEST.into_response();
        }
    };

    let node_name = resolve_proxy_node_name(&headers, &node_id);

    let requested_generation = match required_proxy_tunnel_header(
        &headers,
        aether_contracts::tunnel_security::TUNNEL_GENERATION_HEADER,
        128,
        ProxyTunnelSecurityError::MalformedHeader,
    ) {
        Ok(generation) if valid_proxy_tunnel_token(generation, 1) => generation.to_string(),
        _ => {
            warn!(node_id = %node_id, "proxy connection rejected: invalid tunnel generation header");
            return axum::http::StatusCode::BAD_REQUEST.into_response();
        }
    };

    let max_streams = resolve_proxy_max_streams(&headers, state.max_streams);
    let raw_protocol_version = match required_proxy_tunnel_header(
        &headers,
        aether_contracts::tunnel::TUNNEL_PROTOCOL_VERSION_HEADER,
        3,
        ProxyTunnelSecurityError::MalformedHeader,
    )
    .and_then(|value| {
        value
            .parse::<u8>()
            .ok()
            .filter(|value| {
                (1..=aether_contracts::tunnel::CURRENT_TUNNEL_PROTOCOL_VERSION).contains(value)
            })
            .ok_or(ProxyTunnelSecurityError::MalformedHeader)
    }) {
        Ok(version) => version,
        Err(error) => return error.status_code().into_response(),
    };
    let protocol_version = resolve_proxy_protocol_version(&headers);
    if protocol_version != raw_protocol_version {
        return axum::http::StatusCode::BAD_REQUEST.into_response();
    }
    let stored_security_binding = match state
        .secure_tunnel_binding_for_handshake(&node_id, &requested_generation)
        .await
    {
        Ok(binding) => binding,
        Err(error) => {
            warn!(node_id = %node_id, error = %redact_error_detail(&error), "proxy connection rejected: tunnel security key lookup unavailable");
            return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    let tunnel_security =
        if headers.contains_key(aether_contracts::tunnel_security::TUNNEL_SECURITY_HEADER) {
            match required_proxy_tunnel_header(
                &headers,
                aether_contracts::tunnel_security::TUNNEL_SECURITY_HEADER,
                32,
                ProxyTunnelSecurityError::MissingMode,
            ) {
                Ok(mode) => Some(mode),
                Err(error) => return error.status_code().into_response(),
            }
        } else {
            None
        };
    let stored_security_key = stored_security_binding.as_ref().map(|(key, _)| key.clone());
    if stored_security_binding
        .as_ref()
        .is_some_and(|(_, generation)| generation != &requested_generation)
    {
        warn!(node_id = %node_id, "proxy connection rejected: stale tunnel generation");
        return ProxyTunnelSecurityError::InvalidProof
            .status_code()
            .into_response();
    }
    let (security_key, security_session, management_token_credential, node_generation) =
        match tunnel_security {
            Some(aether_contracts::tunnel_security::TUNNEL_SECURITY_NON_TLS_REQUIRED) => {
                match state
                    .authenticate_proxy_tunnel_security(
                        &headers,
                        &node_id,
                        &requested_generation,
                        protocol_version,
                        stored_security_key,
                    )
                    .await
                {
                    Ok(security) => (
                        Some(security.0),
                        security.1,
                        None,
                        requested_generation.clone(),
                    ),
                    Err(error) => {
                        warn!(node_id = %node_id, error = %redact_error_debug(&error), "proxy connection rejected: invalid secure tunnel handshake");
                        return error.status_code().into_response();
                    }
                }
            }
            Some(_) => {
                return ProxyTunnelSecurityError::UnsupportedMode
                    .status_code()
                    .into_response()
            }
            None if stored_security_key.is_some() => {
                warn!(
                    node_id = %node_id,
                    "proxy connection rejected: registered secure tunnel requires encrypted frames"
                );
                return ProxyTunnelSecurityError::MissingMode
                    .status_code()
                    .into_response();
            }
            None => {
                let client_ip = crate::api::headers::effective_client_ip(&headers, &remote_addr);
                let (credential, node_generation) = match state
                    .authenticate_proxy_tunnel_management_token(&headers, &node_id, client_ip)
                    .await
                {
                    Ok(credential) => credential,
                    Err(error) => {
                        warn!(node_id = %node_id, error = %redact_error_debug(&error), "proxy connection rejected: invalid management token");
                        return error.status_code().into_response();
                    }
                };
                if node_generation != requested_generation {
                    warn!(node_id = %node_id, "proxy connection rejected: stale tunnel generation");
                    return ProxyTunnelSecurityError::InvalidAuthorization
                        .status_code()
                        .into_response();
                }
                (None, String::new(), Some(credential), node_generation)
            }
        };

    let request_permit = match state.try_acquire_request_permit().await {
        Ok(permit) => permit,
        Err(RequestAdmissionError::Local(ConcurrencyError::Saturated { .. }))
        | Err(RequestAdmissionError::Distributed(RuntimeSemaphoreError::Saturated { .. }))
        | Err(RequestAdmissionError::Distributed(RuntimeSemaphoreError::Unavailable { .. })) => {
            return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
        Err(RequestAdmissionError::Local(ConcurrencyError::Closed { gate })) => {
            warn!(
                gate = gate,
                "standalone tunnel relay request concurrency gate is closed"
            );
            return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        Err(RequestAdmissionError::Distributed(RuntimeSemaphoreError::InvalidConfiguration(
            message,
        ))) => {
            warn!(
                error = %message,
                "standalone tunnel relay distributed request gate is invalid"
            );
            return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };

    ws.max_frame_size(64 * 1024 * 1024)
        .on_upgrade(move |socket| {
            hold_admission_permit_until(request_permit, async move {
                proxy_conn::handle_proxy_connection(
                    socket,
                    state.hub,
                    node_id,
                    node_name,
                    node_generation,
                    max_streams,
                    protocol_version,
                    security_key,
                    security_session,
                    management_token_credential,
                    state.proxy_conn_cfg,
                )
                .await
            })
        })
        .into_response()
}
