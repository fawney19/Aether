use super::{build_test_connection_client, validate_execution_upstream_url};
use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    response::IntoResponse,
    routing::post,
    Router,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

#[tokio::test]
async fn test_connection_client_never_forwards_credentials_across_redirects() {
    let redirected_hits = Arc::new(AtomicUsize::new(0));
    let redirected_hits_for_route = Arc::clone(&redirected_hits);
    let redirected_listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("redirect target listener");
    let redirected_addr = redirected_listener
        .local_addr()
        .expect("redirect target addr");
    let redirected_app = Router::new().route(
        "/capture",
        post(move |request: Request<Body>| {
            let hits = Arc::clone(&redirected_hits_for_route);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                assert!(request.headers().get(header::AUTHORIZATION).is_none());
                StatusCode::OK
            }
        }),
    );
    let redirected_server = tokio::spawn(async move {
        axum::serve(redirected_listener, redirected_app)
            .await
            .expect("redirect target server");
    });

    let source_listener = crate::tests::support::bind_loopback_listener()
        .await
        .expect("redirect source listener");
    let source_addr = source_listener.local_addr().expect("redirect source addr");
    let location = format!("http://{redirected_addr}/capture");
    let source_app = Router::new().route(
        "/redirect",
        post(move || {
            let location = location.clone();
            async move { (StatusCode::FOUND, [(header::LOCATION, location)]).into_response() }
        }),
    );
    let source_server = tokio::spawn(async move {
        axum::serve(source_listener, source_app)
            .await
            .expect("redirect source server");
    });

    let response = build_test_connection_client()
        .expect("client")
        .post(format!("http://{source_addr}/redirect"))
        .header(header::AUTHORIZATION, "Bearer stored-provider-secret")
        .send()
        .await
        .expect("redirect response");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(redirected_hits.load(Ordering::SeqCst), 0);

    source_server.abort();
    redirected_server.abort();
}

#[test]
fn test_connection_target_rejects_private_literals_like_provider_requests() {
    for raw_url in [
        "http://10.0.0.1/v1/chat/completions",
        "http://169.254.169.254/v1/chat/completions",
        "https://10.0.0.1/v1/chat/completions",
        "https://127.0.0.1/v1/chat/completions",
        "https://[::1]/v1/chat/completions",
        "https://198.18.78.41/v1/chat/completions",
    ] {
        assert!(
            validate_execution_upstream_url(raw_url).is_err(),
            "private provider target should be rejected: {raw_url}"
        );
    }
}

#[test]
fn test_connection_target_accepts_public_http_and_https_addresses() {
    for (raw_url, expected_port) in [
        ("http://8.8.8.8/v1/chat", 80),
        ("http://8.8.8.8:8080/v1/chat", 8080),
        ("https://8.8.8.8/v1/chat", 443),
        ("https://[2606:4700:4700::1111]/v1/chat", 443),
    ] {
        let url = validate_execution_upstream_url(raw_url)
            .expect("public HTTP(S) provider target should be valid");
        assert_eq!(url.as_str(), raw_url);
        assert_eq!(url.port_or_known_default(), Some(expected_port));
    }
}

#[tokio::test]
async fn test_connection_target_defers_dns_and_accepts_provider_loopback_urls() {
    for raw_url in [
        "http://127.0.0.1:8080/v1/chat",
        "http://[::1]:8080/v1/chat",
        "http://localhost:8080/v1/chat",
        "https://provider-dns.invalid/v1/chat",
    ] {
        let url = validate_execution_upstream_url(raw_url)
            .expect("target validation must not depend on the current DNS answer");
        let request = build_test_connection_client()
            .expect("client should build without DNS")
            .post(url)
            .build()
            .expect("provider request should build without DNS");
        assert_eq!(request.url().as_str(), raw_url);
    }
}

#[test]
fn test_connection_target_rejects_url_credentials_and_fragments() {
    for raw_url in [
        "https://user:pass@example.com/v1/chat",
        "https://example.com/v1/chat#fragment",
        "http://user:pass@example.com/v1/chat",
        "http://example.com/v1/chat#fragment",
        "ftp://example.com/v1/chat",
    ] {
        assert!(
            validate_execution_upstream_url(raw_url).is_err(),
            "unsafe provider target should be rejected: {raw_url}"
        );
    }
}
