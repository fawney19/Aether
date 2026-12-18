use super::{
    admin_external_models_source_url, classify_admin_external_models_transport_error,
    normalize_admin_external_models_payload, normalize_admin_external_models_proxy_node_id,
    parse_admin_external_models_cache, parse_admin_external_models_source_url,
    read_admin_external_models_cache, resolve_admin_external_models_source,
    set_admin_external_models_source_url_for_tests,
    validate_admin_external_models_source_addresses, ADMIN_EXTERNAL_MODELS_CACHE_MAX_BYTES,
};
use crate::api::handlers::admin::request::AdminAppState;
use crate::tests::{start_server, AppState};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;

#[test]
fn normalizes_external_models_payload_with_official_flags() {
    let payload = json!({
        "openai": {
            "name": "OpenAI",
            "models": {}
        },
        "openrouter": {
            "name": "OpenRouter",
            "models": {}
        }
    });

    let normalized = normalize_admin_external_models_payload(payload);

    assert_eq!(normalized["openai"]["official"], json!(true));
    assert_eq!(normalized["openrouter"]["official"], json!(false));
}

#[test]
fn external_models_proxy_config_only_treats_missing_or_null_as_direct() {
    assert_eq!(
        normalize_admin_external_models_proxy_node_id(None).expect("missing config is direct"),
        None
    );
    assert_eq!(
        normalize_admin_external_models_proxy_node_id(Some(&serde_json::Value::Null))
            .expect("null config is direct"),
        None
    );
    assert!(normalize_admin_external_models_proxy_node_id(Some(&json!("   "))).is_err());
    assert!(normalize_admin_external_models_proxy_node_id(Some(&json!(false))).is_err());
}

#[test]
fn classifies_external_models_transport_errors_without_exposing_details() {
    for (message, expected) in [
        ("request timeout after 300000ms", "timeout"),
        (
            "external models source DNS resolution failed",
            "dns_resolution",
        ),
        (
            "external models source resolves to a private or reserved address",
            "ssrf_blocked",
        ),
        ("external models source URL is invalid", "invalid_url"),
        ("hub relay request failed", "relay"),
        ("invalid proxy configuration", "proxy_config"),
        ("upstream response body exceeds limit", "response_too_large"),
        ("upstream response is not valid JSON", "invalid_json"),
        ("failed to decode content-encoding gzip", "response_decode"),
        ("tcp connect error", "connect"),
        ("external models source returned HTTP 503", "upstream_http"),
        ("invalid upstream header value", "request_build"),
        ("opaque execution failure", "unknown_transport"),
    ] {
        assert_eq!(
            classify_admin_external_models_transport_error(message),
            expected,
            "message={message}"
        );
    }
}

#[test]
fn external_models_source_url_uses_env_override_when_present() {
    let _guard = set_admin_external_models_source_url_for_tests("http://127.0.0.1:12345/api");
    assert_eq!(
        admin_external_models_source_url(),
        "http://127.0.0.1:12345/api"
    );
}

#[test]
fn production_external_models_source_requires_safe_https_url_shape() {
    assert!(parse_admin_external_models_source_url("https://models.dev/api.json", false).is_ok());

    for source_url in [
        "http://models.dev/api.json",
        "file:///etc/passwd",
        "https://user:secret@models.dev/api.json",
        "https://models.dev/api.json?next=http://169.254.169.254",
        "https://models.dev/api.json#fragment",
    ] {
        assert!(
            parse_admin_external_models_source_url(source_url, false).is_err(),
            "source URL should be rejected: {source_url}"
        );
    }
}

#[test]
fn external_models_cache_parser_rejects_oversized_runtime_values() {
    let oversized = "x".repeat(ADMIN_EXTERNAL_MODELS_CACHE_MAX_BYTES + 1);
    assert!(parse_admin_external_models_cache(&oversized).is_none());

    let valid = r#"{"schema_version":2,"proxy_node_id":null,"payload":{}}"#;
    assert!(parse_admin_external_models_cache(valid).is_some());
}

#[tokio::test]
async fn production_external_models_source_rejects_private_ip_literals() {
    for source_url in [
        "https://127.0.0.1/api.json",
        "https://169.254.169.254/latest/meta-data",
        "https://[::1]/api.json",
    ] {
        assert!(
            resolve_admin_external_models_source(source_url, false)
                .await
                .is_err(),
            "private source URL should be rejected: {source_url}"
        );
    }
}

#[test]
fn official_external_models_catalog_allows_benchmarking_fake_ip_addresses() {
    let url =
        url::Url::parse("https://models.dev/api.json").expect("official catalog URL should parse");

    for address in ["198.18.75.234:443", "198.19.255.254:443"] {
        let address = address
            .parse()
            .expect("fake IP socket address should parse");
        assert!(
            validate_admin_external_models_source_addresses(&url, &[address], false).is_ok(),
            "official catalog should accept local proxy fake IP {address}"
        );
    }
}

#[test]
fn custom_external_models_sources_reject_benchmarking_fake_ip_addresses() {
    let fake_ip = "198.18.75.234:443"
        .parse()
        .expect("fake IP socket address should parse");

    for source_url in [
        "https://catalog.example/api.json",
        "https://models.dev/other.json",
        "https://models.dev:444/api.json",
    ] {
        let url = url::Url::parse(source_url).expect("custom catalog URL should parse");
        assert!(
            validate_admin_external_models_source_addresses(&url, &[fake_ip], false).is_err(),
            "custom source must reject the benchmarking fake IP: {source_url}"
        );
    }
}

#[test]
fn official_external_models_catalog_still_rejects_private_addresses() {
    let url =
        url::Url::parse("https://models.dev/api.json").expect("official catalog URL should parse");

    for address in ["127.0.0.1:443", "10.0.0.1:443", "169.254.169.254:443"] {
        let address = address
            .parse()
            .expect("private socket address should parse");
        assert!(
            validate_admin_external_models_source_addresses(&url, &[address], false).is_err(),
            "official catalog must reject private address {address}"
        );
    }
}

#[tokio::test]
async fn read_external_models_fetches_remote_payload_when_cache_missing() {
    let upstream = Router::new().route(
        "/api.json",
        get(|| async {
            Json(json!({
                "openai": {
                    "name": "OpenAI",
                    "models": {
                        "gpt-5": {
                            "name": "GPT-5"
                        }
                    }
                }
            }))
        }),
    );
    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let _guard =
        set_admin_external_models_source_url_for_tests(&format!("{upstream_url}/api.json"));

    let state = AppState::new().expect("gateway should build");
    let payload =
        read_admin_external_models_cache(&AdminAppState::new(&state), "external-models-test")
            .await
            .expect("external models read should succeed")
            .expect("payload should be fetched");

    assert_eq!(payload["openai"]["official"], json!(true));
    assert_eq!(payload["openai"]["models"]["gpt-5"]["name"], json!("GPT-5"));

    upstream_handle.abort();
}

#[tokio::test]
async fn direct_external_models_fetch_does_not_follow_redirects() {
    let upstream = Router::new()
        .route(
            "/redirect",
            get(|| async { axum::response::Redirect::temporary("/api.json") }),
        )
        .route(
            "/api.json",
            get(|| async {
                Json(json!({
                    "openai": {
                        "name": "redirected payload",
                        "models": {}
                    }
                }))
            }),
        );
    let (upstream_url, upstream_handle) = start_server(upstream).await;
    let _guard =
        set_admin_external_models_source_url_for_tests(&format!("{upstream_url}/redirect"));

    let state = AppState::new().expect("gateway should build");
    let payload =
        read_admin_external_models_cache(&AdminAppState::new(&state), "external-models-redirect")
            .await
            .expect("external models read should not fail");

    assert!(payload.is_none(), "redirected payload must not be accepted");
    upstream_handle.abort();
}
