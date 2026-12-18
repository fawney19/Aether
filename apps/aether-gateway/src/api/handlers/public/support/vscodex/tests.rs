use super::{vscodex_ws_authentication_succeeded, VscodexWsIpConnectionLimiter};
use std::sync::Arc;
use tokio_tungstenite::tungstenite::Message;

#[test]
fn vscodex_ws_ip_limiter_releases_and_removes_inactive_ips() {
    let limiter = Arc::new(VscodexWsIpConnectionLimiter::new(1));
    let client_ip = "198.51.100.10".parse().expect("IP should parse");

    let permit = limiter
        .try_acquire(client_ip)
        .expect("first connection should acquire");
    assert_eq!(limiter.active_ip_count(), 1);
    assert!(limiter.try_acquire(client_ip).is_none());

    drop(permit);
    assert_eq!(limiter.active_ip_count(), 0);
    assert!(limiter.try_acquire(client_ip).is_some());
}

#[test]
fn vscodex_ws_ip_limiter_releases_only_after_sidecar_auth_success() {
    assert!(vscodex_ws_authentication_succeeded(&Message::Text(
        r#"{"type":"auth.ok","role":"operator"}"#.into()
    )));
    assert!(!vscodex_ws_authentication_succeeded(&Message::Text(
        r#"{"type":"auth","token":"client-controlled"}"#.into()
    )));
    assert!(!vscodex_ws_authentication_succeeded(&Message::Binary(
        br#"{"type":"auth.ok"}"#.to_vec().into()
    )));
}
