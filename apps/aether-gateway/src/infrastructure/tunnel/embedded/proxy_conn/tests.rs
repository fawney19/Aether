#[cfg(feature = "testkit")]
#[tokio::test]
async fn slow_heartbeat_does_not_block_response_frames() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message as ClientMessage};

    let called = Arc::new(AtomicUsize::new(0));
    let callback_called = Arc::clone(&called);
    let control_plane = super::super::control_plane::ControlPlaneClient::local(
        move |_, _| {
            callback_called.fetch_add(1, Ordering::SeqCst);
            Box::pin(std::future::pending())
        },
        |_, _, _, _| Box::pin(async { Ok(()) }),
    );
    let data = crate::data::GatewayDataState::with_tunnel_management_auth_for_testkit(
        "heartbeat-test",
        "heartbeat-generation",
        "ae-tunnel-harness-management-token",
        aether_crypto::DEVELOPMENT_ENCRYPTION_KEY,
    )
    .unwrap();
    let state = super::super::AppState::new(
        control_plane,
        ConnConfig {
            ping_interval: Duration::from_secs(60),
            idle_timeout: Duration::ZERO,
            outbound_queue_capacity: 128,
        },
        16,
    )
    .with_data(Arc::new(data));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = super::super::build_router_with_state(state.clone());
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap();
    });
    let mut request = format!("ws://{address}/api/internal/proxy-tunnel")
        .into_client_request()
        .unwrap();
    let headers = request.headers_mut();
    headers.insert("x-node-id", "heartbeat-test".parse().unwrap());
    headers.insert(
        aether_contracts::tunnel_security::TUNNEL_GENERATION_HEADER,
        "heartbeat-generation".parse().unwrap(),
    );
    headers.insert(
        aether_contracts::tunnel::TUNNEL_PROTOCOL_VERSION_HEADER,
        "3".parse().unwrap(),
    );
    headers.insert(
        "authorization",
        "Bearer ae-tunnel-harness-management-token".parse().unwrap(),
    );
    let (mut websocket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    let hello = HelloPayload {
        protocol_version: 3,
        capabilities: vec![],
        session_id: None,
        replica_id: None,
    };
    websocket
        .send(ClientMessage::Binary(protocol::encode_hello(&hello).into()))
        .await
        .unwrap();
    websocket
        .send(ClientMessage::Binary(
            protocol::encode_settings(&super::super::hub::local_settings()).into(),
        ))
        .await
        .unwrap();
    let ClientMessage::Binary(settings) = websocket.next().await.unwrap().unwrap() else {
        panic!("expected SETTINGS")
    };
    assert_eq!(Frame::decode(settings).unwrap().msg_type, MsgType::Settings);
    tokio::time::timeout(Duration::from_secs(1), async {
        while !state.hub.has_local_proxy("heartbeat-test") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let meta: protocol::RequestMeta = serde_json::from_value(serde_json::json!({
        "method": "GET", "url": "https://example.com", "headers": {}, "stream": true, "timeout": 10
    }))
    .unwrap();
    let stream = state
        .hub
        .open_local_stream("heartbeat-test", &meta)
        .await
        .unwrap();
    let ClientMessage::Binary(request) = websocket.next().await.unwrap().unwrap() else {
        panic!("expected request headers")
    };
    let stream_id = Frame::decode(request).unwrap().stream_id;
    let heartbeat = Frame::control(
        MsgType::HeartbeatData,
        serde_json::to_vec(&serde_json::json!({"node_id": "heartbeat-test"})).unwrap(),
    );
    websocket
        .send(ClientMessage::Binary(heartbeat.encode()))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        while called.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    for _ in 0..8 {
        websocket
            .send(ClientMessage::Binary(heartbeat.encode()))
            .await
            .unwrap();
    }
    let response = Frame::new(
        stream_id,
        MsgType::ResponseHeaders,
        0,
        serde_json::to_vec(&serde_json::json!({"status": 200, "headers": []})).unwrap(),
    );
    websocket
        .send(ClientMessage::Binary(response.encode()))
        .await
        .unwrap();
    assert_eq!(
        stream
            .wait_headers(Duration::from_secs(1))
            .await
            .unwrap()
            .status,
        200
    );
    assert_eq!(called.load(Ordering::SeqCst), 1);
    state.hub.request_close_all_proxies();
    tokio::time::timeout(Duration::from_secs(1), async {
        while state.hub.has_local_proxy("heartbeat-test") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    server.abort();
    let _ = server.await;
}

use super::*;

const KEY: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";
const SESSION: &str = "0123456789abcdef0123456789abcdef";
const PROTOCOL_VERSION: u8 = 3;

fn codecs() -> (SecureFrameCodec, SecureFrameCodec) {
    (
        SecureFrameCodec::new(KEY, SESSION, TunnelSecurityRole::Client).expect("client codec"),
        SecureFrameCodec::new(KEY, SESSION, TunnelSecurityRole::Server).expect("server codec"),
    )
}

fn hello_frame(protocol_version: u8, session_id: &str) -> Frame {
    Frame::control(
        MsgType::Hello,
        serde_json::to_vec(&HelloPayload {
            protocol_version,
            capabilities: vec!["flow-control".to_string()],
            session_id: Some(session_id.to_string()),
            replica_id: None,
        })
        .expect("hello payload"),
    )
}

#[test]
fn authenticated_proxy_hello_accepts_bound_encrypted_control_frame() {
    let (client, server) = codecs();
    let encrypted = client
        .encrypt_frame(hello_frame(PROTOCOL_VERSION, SESSION))
        .expect("encrypted HELLO");

    let clear = validate_authenticated_proxy_hello(encrypted, &server, PROTOCOL_VERSION, SESSION)
        .expect("authenticated HELLO");
    let frame = Frame::decode(bytes::Bytes::from(clear)).expect("clear HELLO");

    assert_eq!(frame.stream_id, 0);
    assert_eq!(frame.msg_type, MsgType::Hello);
}

#[test]
fn authenticated_proxy_hello_advances_shared_receive_sequence() {
    let (client, server) = codecs();
    let encrypted_hello = client
        .encrypt_frame(hello_frame(PROTOCOL_VERSION, SESSION))
        .expect("encrypted HELLO");
    validate_authenticated_proxy_hello(encrypted_hello, &server, PROTOCOL_VERSION, SESSION)
        .expect("authenticated HELLO");

    let encrypted_settings = client
        .encrypt_frame(Frame::control(MsgType::Settings, bytes::Bytes::new()))
        .expect("encrypted SETTINGS");
    let settings = server
        .decrypt_frame(Frame::decode(encrypted_settings).expect("wire SETTINGS"))
        .expect("next sequence should decrypt");

    assert_eq!(settings.msg_type, MsgType::Settings);
}

#[test]
fn authenticated_proxy_hello_rejects_non_encrypted_or_wrong_frame() {
    let (_, server) = codecs();
    let clear = hello_frame(PROTOCOL_VERSION, SESSION).encode();
    assert_eq!(
        validate_authenticated_proxy_hello(clear, &server, PROTOCOL_VERSION, SESSION),
        Err(ProxyHelloValidationError::DecryptionFailed)
    );

    let (client, server) = codecs();
    let encrypted = client
        .encrypt_frame(Frame::control(MsgType::Settings, bytes::Bytes::new()))
        .expect("encrypted SETTINGS");
    assert_eq!(
        validate_authenticated_proxy_hello(encrypted, &server, PROTOCOL_VERSION, SESSION),
        Err(ProxyHelloValidationError::UnexpectedFrame)
    );

    let (client, server) = codecs();
    let encrypted = client
        .encrypt_frame(Frame::new(
            1,
            MsgType::Hello,
            0,
            hello_frame(PROTOCOL_VERSION, SESSION).payload,
        ))
        .expect("encrypted stream HELLO");
    assert_eq!(
        validate_authenticated_proxy_hello(encrypted, &server, PROTOCOL_VERSION, SESSION),
        Err(ProxyHelloValidationError::UnexpectedFrame)
    );
}

#[test]
fn authenticated_proxy_hello_rejects_protocol_or_session_mismatch() {
    let (client, server) = codecs();
    let encrypted = client
        .encrypt_frame(hello_frame(PROTOCOL_VERSION - 1, SESSION))
        .expect("encrypted HELLO");
    assert_eq!(
        validate_authenticated_proxy_hello(encrypted, &server, PROTOCOL_VERSION, SESSION),
        Err(ProxyHelloValidationError::ProtocolVersionMismatch)
    );

    let (client, server) = codecs();
    let encrypted = client
        .encrypt_frame(hello_frame(PROTOCOL_VERSION, "different-session"))
        .expect("encrypted HELLO");
    assert_eq!(
        validate_authenticated_proxy_hello(encrypted, &server, PROTOCOL_VERSION, SESSION),
        Err(ProxyHelloValidationError::SecuritySessionMismatch)
    );
}

#[test]
fn authenticated_proxy_hello_rejects_malformed_or_ambiguous_frame() {
    let (client, server) = codecs();
    let mut encrypted = client
        .encrypt_frame(hello_frame(PROTOCOL_VERSION, SESSION))
        .expect("encrypted HELLO")
        .to_vec();
    encrypted.push(0);
    assert_eq!(
        validate_authenticated_proxy_hello(
            bytes::Bytes::from(encrypted),
            &server,
            PROTOCOL_VERSION,
            SESSION,
        ),
        Err(ProxyHelloValidationError::MalformedFrame)
    );

    let (client, server) = codecs();
    let encrypted = client
        .encrypt_frame(Frame::control(
            MsgType::Hello,
            bytes::Bytes::from_static(b"not-json"),
        ))
        .expect("encrypted malformed HELLO");
    assert_eq!(
        validate_authenticated_proxy_hello(encrypted, &server, PROTOCOL_VERSION, SESSION),
        Err(ProxyHelloValidationError::InvalidPayload)
    );
}
