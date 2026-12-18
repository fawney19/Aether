use super::{
    bounded_send, build_websocket_client, guarded_websocket_upstream_url,
    resolve_websocket_proxy_url, responses_websocket_error_event,
    responses_websocket_error_event_with_stream_id, websocket_handshake_headers,
    websocket_relay_frame_queue, websocket_response_headers, websocket_upstream_url,
    UpstreamWebSocketErrorCodes, WebSocketRelayPumpControl, WebSocketRelayQueueError,
    WebSocketWriteError, RELAY_FRAME_QUEUE_CAPACITY, RELAY_WRITE_TIMEOUT, TEARDOWN_WRITE_TIMEOUT,
};
use crate::api::frontdoor_loop_guard::configured_gateway_frontdoor_base_url;
use crate::execution::serving::AiExecutionDecision;
use aether_contracts::{ProxySnapshot, ResolvedTransportProfile};
use axum::http::HeaderMap;
use std::collections::BTreeMap;
use std::time::Duration;

#[tokio::test]
async fn a_peer_that_never_drains_its_window_times_out_instead_of_pinning_the_relay() {
    let stalled = std::future::pending::<Result<(), ()>>();

    let outcome = bounded_send(Duration::from_millis(1), stalled).await;

    assert_eq!(outcome, Err(WebSocketWriteError::TimedOut));
}

#[tokio::test]
async fn a_socket_error_is_reported_separately_from_a_stalled_peer() {
    let outcome = bounded_send(RELAY_WRITE_TIMEOUT, std::future::ready(Err(()))).await;

    assert_eq!(outcome, Err(WebSocketWriteError::Failed));
    assert_eq!(WebSocketWriteError::Failed.as_str(), "write_failed");
    assert_eq!(WebSocketWriteError::TimedOut.as_str(), "write_timeout");
    assert_eq!(WebSocketWriteError::Cancelled.as_str(), "write_cancelled");
}

#[tokio::test]
async fn relay_frame_queue_is_bounded_and_fifo() {
    let (sender, mut receiver) = websocket_relay_frame_queue();
    for frame in 0..RELAY_FRAME_QUEUE_CAPACITY {
        sender
            .try_send(frame)
            .expect("the configured burst buffer should accept this frame");
    }
    assert!(matches!(
        sender.try_send(RELAY_FRAME_QUEUE_CAPACITY),
        Err(tokio::sync::mpsc::error::TrySendError::Full(_))
    ));
    for expected in 0..RELAY_FRAME_QUEUE_CAPACITY {
        assert_eq!(receiver.recv().await, Some(expected));
    }
}

#[tokio::test]
async fn relay_cancellation_interrupts_a_full_queue_without_waiting_for_capacity() {
    let control = WebSocketRelayPumpControl::new();
    let (sender, _receiver) = websocket_relay_frame_queue();
    for frame in 0..RELAY_FRAME_QUEUE_CAPACITY {
        sender.try_send(frame).expect("queue should fill exactly");
    }
    let enqueue = control.enqueue(&sender, RELAY_FRAME_QUEUE_CAPACITY);
    tokio::pin!(enqueue);
    assert!(tokio::time::timeout(Duration::from_millis(5), &mut enqueue)
        .await
        .is_err());

    control.cancel();
    assert_eq!(
        tokio::time::timeout(Duration::from_millis(100), enqueue)
            .await
            .expect("cancellation should wake a blocked producer"),
        Err(WebSocketRelayQueueError::Cancelled)
    );
}

#[tokio::test]
async fn relay_cancellation_interrupts_a_stalled_socket_write() {
    let control = WebSocketRelayPumpControl::new();
    let write = control.send(std::future::pending::<Result<(), ()>>());
    tokio::pin!(write);
    assert!(tokio::time::timeout(Duration::from_millis(5), &mut write)
        .await
        .is_err());

    control.cancel();
    assert_eq!(
        tokio::time::timeout(Duration::from_millis(100), write)
            .await
            .expect("cancellation should wake a stalled writer"),
        Err(WebSocketWriteError::Cancelled)
    );
}

#[tokio::test]
async fn a_write_that_completes_within_its_budget_succeeds() {
    let outcome = bounded_send(RELAY_WRITE_TIMEOUT, std::future::ready(Ok::<(), ()>(()))).await;

    assert_eq!(outcome, Ok(()));
}

#[test]
fn teardown_writes_are_given_a_shorter_budget_than_relayed_frames() {
    assert!(TEARDOWN_WRITE_TIMEOUT < RELAY_WRITE_TIMEOUT);
}

#[test]
fn upstream_handshake_observability_drops_credential_bearing_headers() {
    let mut headers = HeaderMap::new();
    headers.insert("x-codex-primary-used-percent", "10".parse().unwrap());
    headers.insert("x-request-id", "request-123".parse().unwrap());
    headers.insert("set-cookie", "session=secret".parse().unwrap());
    headers.insert("www-authenticate", "Bearer secret".parse().unwrap());
    headers.insert("authentication-info", "nextnonce=secret".parse().unwrap());

    let retained = websocket_response_headers(&headers);

    assert_eq!(
        retained
            .get("x-codex-primary-used-percent")
            .map(String::as_str),
        Some("10")
    );
    assert_eq!(
        retained.get("x-request-id").map(String::as_str),
        Some("request-123")
    );
    assert!(!retained.contains_key("set-cookie"));
    assert!(!retained.contains_key("www-authenticate"));
    assert!(!retained.contains_key("authentication-info"));
}

#[test]
fn builds_a_client_compatible_responses_error_event() {
    let event = responses_websocket_error_event(
        400,
        "invalid_request_error",
        "previous_response_not_found",
        "Previous response was not found.",
    );

    assert_eq!(event["type"], "error");
    assert_eq!(event["status"], 400);
    assert_eq!(event["error"]["type"], "invalid_request_error");
    assert_eq!(event["error"]["code"], "previous_response_not_found");
    assert_eq!(
        event["error"]["message"],
        "Previous response was not found."
    );
    assert!(event.get("stream_id").is_none());
}

#[test]
fn request_scoped_responses_errors_include_the_validated_named_stream() {
    let event = responses_websocket_error_event_with_stream_id(
        400,
        "gateway_error",
        "responses_websocket_named_stream_unsupported",
        "Named streams are not supported.",
        Some("main-lane_1.test"),
    );

    assert_eq!(event["stream_id"], "main-lane_1.test");
    assert_eq!(
        event["error"]["code"],
        "responses_websocket_named_stream_unsupported"
    );
}

#[test]
fn maps_http_url_to_websocket_url_without_losing_path_or_query() {
    for (http_scheme, websocket_scheme) in [("https", "wss"), ("http", "ws")] {
        let url = websocket_upstream_url(
            &format!("{http_scheme}://example.test:8080/backend-api/codex/responses?x=1"),
            "invalid",
        )
        .expect("URL should be converted");
        assert_eq!(
            url.as_str(),
            format!("{websocket_scheme}://example.test:8080/backend-api/codex/responses?x=1")
        );
    }
}

#[test]
fn rejects_upstream_url_with_credentials() {
    assert!(websocket_upstream_url("https://token@example.test/responses", "invalid").is_err());
}

#[test]
fn websocket_upstream_url_accepts_ws_and_wss_with_safe_targets() {
    for allowed in [
        "wss://example.test/v1/responses",
        "https://example.test/v1/responses",
        "ws://example.test:8080/v1/responses",
        "http://example.test:8080/v1/responses",
        "http://8.8.8.8:8080/v1/responses",
        "wss://8.8.8.8/v1/responses",
        "ws://[2606:4700:4700::1111]:8080/v1/responses",
        "wss://[2606:4700:4700::1111]/v1/responses",
        "ws://localhost:8080/v1/responses",
        "http://127.42.0.1:8080/v1/responses",
        "ws://[::1]:8080/v1/responses",
    ] {
        assert!(
            websocket_upstream_url(allowed, "invalid").is_ok(),
            "{allowed}"
        );
    }
    for rejected in [
        "http://10.0.0.1/v1/responses",
        "wss://10.0.0.1/v1/responses",
        "wss://127.0.0.1/v1/responses",
        "wss://[::1]/v1/responses",
        "wss://[fd00::1]/v1/responses",
        "wss://[::ffff:127.0.0.1]/v1/responses",
        "wss://169.254.169.254/v1/responses",
        "wss://198.18.78.41/v1/responses",
        "wss://198.19.1.2/v1/responses",
        "ws://0.0.0.0:8080/v1/responses",
        "ws://[::ffff:127.0.0.1]:8080/v1/responses",
        "wss://example.test/v1/responses#secret",
        "ws://example.test/v1/responses#secret",
        "http://token@example.test/v1/responses",
        "ws://token@example.test/v1/responses",
        "ftp://example.test/v1/responses",
    ] {
        assert!(
            websocket_upstream_url(rejected, "invalid").is_err(),
            "{rejected}"
        );
    }
}

#[tokio::test]
async fn websocket_client_build_defers_provider_dns_for_all_transport_profiles() {
    let errors = UpstreamWebSocketErrorCodes {
        upstream_url_missing: "missing",
        upstream_url_invalid: "upstream_invalid",
        frontdoor_self_loop: "frontdoor_self_loop",
        headers_invalid: "headers_invalid",
        client_build_failed: "client_build_failed",
        proxy_invalid: "proxy_invalid",
        tunnel_proxy_unsupported: "tunnel_unsupported",
        handshake_failed: "handshake_failed",
        upgrade_rejected: "upgrade_rejected",
        upgrade_failed: "upgrade_failed",
    };
    for profile in [
        None,
        Some(ResolvedTransportProfile {
            profile_id: "chrome136".to_string(),
            backend: aether_contracts::TRANSPORT_BACKEND_BROWSER_WREQ.to_string(),
            ..Default::default()
        }),
    ] {
        for proxy in [
            None,
            Some(ProxySnapshot {
                enabled: Some(false),
                url: Some("http://proxy.invalid:8080".to_string()),
                ..Default::default()
            }),
            Some(ProxySnapshot {
                enabled: Some(true),
                url: Some("http://proxy.invalid:8080".to_string()),
                ..Default::default()
            }),
            Some(ProxySnapshot {
                enabled: Some(true),
                url: Some("socks5h://proxy.invalid:1080".to_string()),
                ..Default::default()
            }),
        ] {
            let mut decision: AiExecutionDecision = serde_json::from_value(serde_json::json!({
                "action": "proxy",
                "upstream_url": "wss://upstream.invalid/v1/responses"
            }))
            .expect("minimal provider decision should deserialize");
            decision.transport_profile = profile.clone();
            decision.proxy = proxy;

            build_websocket_client(&decision, errors)
                .expect("building a client must not resolve the provider or proxy hostname");
        }
    }
}

#[test]
fn active_websocket_proxy_without_a_target_fails_closed() {
    let errors = UpstreamWebSocketErrorCodes {
        upstream_url_missing: "missing",
        upstream_url_invalid: "upstream_invalid",
        frontdoor_self_loop: "frontdoor_self_loop",
        headers_invalid: "headers_invalid",
        client_build_failed: "client_build_failed",
        proxy_invalid: "proxy_invalid",
        tunnel_proxy_unsupported: "tunnel_unsupported",
        handshake_failed: "handshake_failed",
        upgrade_rejected: "upgrade_rejected",
        upgrade_failed: "upgrade_failed",
    };
    let missing = ProxySnapshot {
        enabled: Some(true),
        ..ProxySnapshot::default()
    };
    assert_eq!(
        resolve_websocket_proxy_url(Some(&missing), errors),
        Err("proxy_invalid")
    );

    let tunnel = ProxySnapshot {
        enabled: Some(true),
        mode: Some("tunnel".to_string()),
        ..ProxySnapshot::default()
    };
    assert_eq!(
        resolve_websocket_proxy_url(Some(&tunnel), errors),
        Err("tunnel_unsupported")
    );
}

#[tokio::test]
async fn websocket_handshake_keeps_provider_dns_remote_for_http_and_socks_proxies() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let errors = UpstreamWebSocketErrorCodes {
        upstream_url_missing: "missing",
        upstream_url_invalid: "upstream_invalid",
        frontdoor_self_loop: "frontdoor_self_loop",
        headers_invalid: "headers_invalid",
        client_build_failed: "client_build_failed",
        proxy_invalid: "proxy_invalid",
        tunnel_proxy_unsupported: "tunnel_unsupported",
        handshake_failed: "handshake_failed",
        upgrade_rejected: "upgrade_rejected",
        upgrade_failed: "upgrade_failed",
    };
    for profile in [
        None,
        Some(ResolvedTransportProfile {
            profile_id: "chrome136".to_string(),
            backend: aether_contracts::TRANSPORT_BACKEND_BROWSER_WREQ.to_string(),
            ..Default::default()
        }),
    ] {
        for scheme in ["http", "socks5", "socks5h"] {
            let listener = crate::tests::support::bind_loopback_listener()
                .await
                .unwrap();
            let proxy_addr = listener.local_addr().unwrap();
            let (release, released) = tokio::sync::oneshot::channel::<()>();
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                if scheme != "http" {
                    let mut greeting = [0; 2];
                    stream.read_exact(&mut greeting).await.unwrap();
                    assert_eq!(greeting[0], 5);
                    let mut methods = vec![0; greeting[1] as usize];
                    stream.read_exact(&mut methods).await.unwrap();
                    assert!(methods.contains(&0));
                    stream.write_all(&[5, 0]).await.unwrap();

                    let mut request = [0; 4];
                    stream.read_exact(&mut request).await.unwrap();
                    assert_eq!(
                        request,
                        [5, 1, 0, 3],
                        "proxy must receive a domain, not an IP"
                    );
                    let host_len = stream.read_u8().await.unwrap();
                    let mut host = vec![0; host_len as usize];
                    stream.read_exact(&mut host).await.unwrap();
                    assert_eq!(host, b"provider-dns.invalid");
                    assert_eq!(stream.read_u16().await.unwrap(), 80);
                    stream
                        .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 80])
                        .await
                        .unwrap();
                }
                let socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                let _ = released.await;
                drop(socket);
            });
            let mut decision: AiExecutionDecision = serde_json::from_value(serde_json::json!({
                "action": "proxy",
                "upstream_url": "ws://provider-dns.invalid/v1/responses",
                "proxy": {"enabled": true, "url": format!("{scheme}://{proxy_addr}")}
            }))
            .unwrap();
            decision.transport_profile = profile.clone();
            let connection = tokio::time::timeout(
                    Duration::from_secs(5),
                    super::connect_upstream_websocket(
                        &decision,
                        crate::api::handlers::proxy::websocket::session::RESPONSES_WEBSOCKET_SESSION_LIMITS,
                        errors,
                    ),
                )
                .await
                .expect("proxied handshake must not wait for local provider DNS")
                .unwrap_or_else(|error| panic!("{scheme} handshake failed: {error}"));
            release.send(()).unwrap();
            tokio::time::timeout(Duration::from_secs(5), server)
                .await
                .unwrap()
                .unwrap();
            drop(connection);
        }
    }
}

#[test]
fn rejects_responses_websocket_frontdoor_self_loop_before_connecting() {
    let base_url = configured_gateway_frontdoor_base_url();
    let raw_url = format!("{base_url}/v1/responses");

    assert_eq!(
        guarded_websocket_upstream_url(
            raw_url.as_str(),
            "responses_upstream_url_invalid",
            "responses_websocket_frontdoor_self_loop",
        ),
        Err("responses_websocket_frontdoor_self_loop")
    );
}

#[test]
fn websocket_proxy_url_must_be_an_allowed_origin() {
    let errors = UpstreamWebSocketErrorCodes {
        upstream_url_missing: "missing",
        upstream_url_invalid: "upstream_invalid",
        frontdoor_self_loop: "frontdoor_self_loop",
        headers_invalid: "headers_invalid",
        client_build_failed: "client_build_failed",
        proxy_invalid: "proxy_invalid",
        tunnel_proxy_unsupported: "tunnel_unsupported",
        handshake_failed: "handshake_failed",
        upgrade_rejected: "upgrade_rejected",
        upgrade_failed: "upgrade_failed",
    };

    for value in [
        "file:///tmp/proxy",
        "http://proxy.example:8080/path",
        "http://proxy.example:8080?token=secret",
        "http://proxy.example:8080#fragment",
        "http://alice:password@proxy.example:8080",
    ] {
        let proxy = ProxySnapshot {
            enabled: Some(true),
            url: Some(value.to_string()),
            ..ProxySnapshot::default()
        };
        assert_eq!(
            resolve_websocket_proxy_url(Some(&proxy), errors),
            Err("proxy_invalid"),
            "proxy URL should be rejected: {value}"
        );
    }

    let authenticated_node = ProxySnapshot {
        enabled: Some(true),
        node_id: Some("manual-node-1".to_string()),
        url: Some("http://alice:password@proxy.example:8080".to_string()),
        ..ProxySnapshot::default()
    };
    assert_eq!(
        resolve_websocket_proxy_url(Some(&authenticated_node), errors),
        Ok(Some(
            "http://alice:password@proxy.example:8080/".to_string()
        ))
    );

    let socks = ProxySnapshot {
        enabled: Some(true),
        url: Some("socks5://proxy.example:1080".to_string()),
        ..ProxySnapshot::default()
    };
    assert_eq!(
        resolve_websocket_proxy_url(Some(&socks), errors),
        Ok(Some("socks5h://proxy.example:1080".to_string()))
    );
}

#[test]
fn rejects_live_direct_and_sideband_frontdoor_self_loops_before_connecting() {
    let base_url = configured_gateway_frontdoor_base_url();

    for path in ["/v1/live", "/v1/live/rtc_test"] {
        let raw_url = format!("{base_url}{path}");
        assert_eq!(
            guarded_websocket_upstream_url(
                raw_url.as_str(),
                "codex_live_upstream_url_invalid",
                "codex_live_websocket_frontdoor_self_loop",
            ),
            Err("codex_live_websocket_frontdoor_self_loop"),
            "{path} must be rejected before an upstream handshake"
        );
    }
}

#[test]
fn upstream_handshake_keeps_provider_auth_but_drops_transport_managed_headers() {
    let provider_headers = BTreeMap::from([
        (
            "authorization".to_string(),
            "Bearer provider-token".to_string(),
        ),
        ("x-api-key".to_string(), "provider-api-key".to_string()),
        (
            "cookie".to_string(),
            "provider_session=provider-cookie".to_string(),
        ),
        (
            "connection".to_string(),
            "keep-alive, x-provider-hop".to_string(),
        ),
        ("x-provider-hop".to_string(), "must-not-pass".to_string()),
        ("upgrade".to_string(), "websocket".to_string()),
        (
            "sec-websocket-key".to_string(),
            "downstream-nonce".to_string(),
        ),
        (
            "sec-websocket-future-field".to_string(),
            "future-value".to_string(),
        ),
        (
            "proxy-authorization".to_string(),
            "Basic must-not-pass".to_string(),
        ),
        ("x-provider-header".to_string(), "safe".to_string()),
    ]);

    let headers = websocket_handshake_headers(&provider_headers, "invalid")
        .expect("provider headers should be valid");

    assert_eq!(
        headers
            .get("authorization")
            .and_then(|value| value.to_str().ok()),
        Some("Bearer provider-token")
    );
    assert_eq!(
        headers
            .get("x-api-key")
            .and_then(|value| value.to_str().ok()),
        Some("provider-api-key")
    );
    assert_eq!(
        headers.get("cookie").and_then(|value| value.to_str().ok()),
        Some("provider_session=provider-cookie")
    );
    assert_eq!(
        headers
            .get("x-provider-header")
            .and_then(|value| value.to_str().ok()),
        Some("safe")
    );
    for name in [
        "connection",
        "x-provider-hop",
        "upgrade",
        "sec-websocket-key",
        "sec-websocket-future-field",
        "proxy-authorization",
    ] {
        assert!(headers.get(name).is_none(), "{name} must not survive");
    }
}
