use aether_contracts::ProxySnapshot;
use serde_json::json;

use super::admin_provider_transport_proxy_snapshot;

#[test]
fn connector_proxy_snapshot_keeps_invalid_explicit_value_fail_closed() {
    let snapshot = admin_provider_transport_proxy_snapshot(&json!("http://proxy.example:8080"))
        .expect("invalid explicit proxy should remain represented");
    assert_eq!(snapshot.mode.as_deref(), Some("unavailable"));
    assert!(snapshot.url.is_none());
}

#[test]
fn connector_proxy_snapshot_keeps_missing_url_fail_closed() {
    let snapshot = admin_provider_transport_proxy_snapshot(&json!({
        "proxy_url": "http://proxy.example:8080"
    }))
    .expect("invalid explicit proxy should remain represented");
    assert_eq!(snapshot.mode.as_deref(), Some("unavailable"));
    assert!(snapshot.url.is_none());
}

#[test]
fn connector_proxy_snapshot_keeps_current_object_shape() {
    assert_eq!(
        admin_provider_transport_proxy_snapshot(&json!({
            "url": "http://proxy.example:8080",
            "username": "alice",
            "password": "secret",
            "mode": "http",
            "label": "manual"
        })),
        Some(ProxySnapshot {
            enabled: Some(true),
            mode: Some("http".to_string()),
            node_id: None,
            label: Some("manual".to_string()),
            url: Some("http://alice:secret@proxy.example:8080/".to_string()),
            extra: None,
        })
    );
}

#[test]
fn connector_proxy_auth_injection_failure_is_not_unauthenticated_fallback() {
    for value in [
        json!({
            "url": "http://proxy.example:8080",
            "password": "secret"
        }),
        json!({
            "url": "not a proxy url",
            "username": "alice",
            "password": "secret"
        }),
        json!({
            "url": "mailto:proxy@example.com",
            "username": "alice"
        }),
    ] {
        let snapshot = admin_provider_transport_proxy_snapshot(&value)
            .expect("invalid explicit proxy should remain represented");
        assert_eq!(snapshot.mode.as_deref(), Some("unavailable"));
        assert!(snapshot.url.is_none());
    }
}

#[test]
fn disabled_connector_proxy_allows_lower_priority_resolution() {
    assert_eq!(
        admin_provider_transport_proxy_snapshot(&json!({
            "enabled": false,
            "url": "http://proxy.example:8080"
        })),
        None
    );
}
