use super::{
    decode_response_bytes_with_limit, execution_body_bytes, identity_oauth_endpoint_policy,
    identity_oauth_origin_allows_benchmarking_dns, identity_oauth_redirect_policy,
    identity_oauth_route, oauth_execution_plan, parse_identity_oauth_endpoint,
    resolve_identity_oauth_endpoint, validate_identity_oauth_resolved_addrs,
    IdentityOAuthEndpointPolicy, IdentityOAuthRoute,
};
use aether_contracts::{ProxySnapshot, ResponseBody, EXECUTION_REQUEST_FOLLOW_REDIRECTS_HEADER};
use aether_oauth::network::{
    OAuthHttpRequest, OAuthNetworkContext, OAuthNetworkPolicy, OAuthTimeouts,
};
use std::collections::BTreeMap;
use std::io::Write;
use std::net::SocketAddr;

fn identity_request(proxy: Option<ProxySnapshot>) -> OAuthHttpRequest {
    OAuthHttpRequest {
        request_id: "identity-oauth:test".to_string(),
        method: reqwest::Method::GET,
        url: "https://oauth.example.test/userinfo".to_string(),
        headers: BTreeMap::new(),
        content_type: None,
        json_body: None,
        body_bytes: None,
        network: OAuthNetworkContext {
            policy: OAuthNetworkPolicy::DirectOrSystemProxy,
            requirement: aether_oauth::network::NetworkRequirement::Optional,
            proxy,
            timeouts: OAuthTimeouts::DIRECT_DEFAULT,
        },
        transport_profile: None,
    }
}

#[tokio::test]
async fn private_ip_literal_is_rejected_before_connect() {
    let error = resolve_identity_oauth_endpoint(
        "https://127.0.0.1/token",
        IdentityOAuthEndpointPolicy::PublicHttps,
    )
    .await
    .expect_err("loopback identity endpoint must be rejected");

    assert!(error.to_string().contains("private or reserved"));
}

#[test]
fn public_https_endpoint_and_resolved_addresses_are_accepted_without_dns() {
    let (url, host, port) = parse_identity_oauth_endpoint(
        "https://oauth.example.test/token?flow=login",
        IdentityOAuthEndpointPolicy::PublicHttps,
    )
    .expect("public HTTPS URL should parse");
    let addrs = ["8.8.8.8:443".parse::<SocketAddr>().unwrap()];

    assert_eq!(url.scheme(), "https");
    assert_eq!(host, "oauth.example.test");
    assert_eq!(port, 443);
    validate_identity_oauth_resolved_addrs(&url, &addrs, IdentityOAuthEndpointPolicy::PublicHttps)
        .expect("controlled public address should pass validation");
}

#[test]
fn identity_oauth_rejects_credentials_fragments_and_any_private_dns_answer() {
    assert!(parse_identity_oauth_endpoint(
        "https://user:secret@example.test/token",
        IdentityOAuthEndpointPolicy::PublicHttps,
    )
    .is_err());
    assert!(parse_identity_oauth_endpoint(
        "https://example.test/token#secret",
        IdentityOAuthEndpointPolicy::PublicHttps,
    )
    .is_err());
    assert!(parse_identity_oauth_endpoint(
        "http://example.test/token",
        IdentityOAuthEndpointPolicy::PublicHttps,
    )
    .is_err());

    let mixed = [
        "8.8.8.8:443".parse::<SocketAddr>().unwrap(),
        "10.0.0.4:443".parse::<SocketAddr>().unwrap(),
    ];
    assert!(validate_identity_oauth_resolved_addrs(
        &reqwest::Url::parse("https://example.test/token").unwrap(),
        &mixed,
        IdentityOAuthEndpointPolicy::PublicHttps,
    )
    .is_err());
}

#[test]
fn explicit_test_endpoint_policy_only_allows_loopback_literals() {
    let (_, host, port) = parse_identity_oauth_endpoint(
        "http://127.0.0.1:32123/token",
        IdentityOAuthEndpointPolicy::ExplicitTestLoopback,
    )
    .expect("explicit test loopback URL should parse");
    assert_eq!(host, "127.0.0.1");
    assert_eq!(port, 32123);
    validate_identity_oauth_resolved_addrs(
        &reqwest::Url::parse("http://127.0.0.1:32123/token").unwrap(),
        &["127.0.0.1:32123".parse().unwrap()],
        IdentityOAuthEndpointPolicy::ExplicitTestLoopback,
    )
    .expect("loopback resolution should be accepted for an explicit test endpoint");

    assert!(parse_identity_oauth_endpoint(
        "http://10.0.0.1/token",
        IdentityOAuthEndpointPolicy::ExplicitTestLoopback,
    )
    .is_err());
    assert!(parse_identity_oauth_endpoint(
        "http://localhost/token",
        IdentityOAuthEndpointPolicy::ExplicitTestLoopback,
    )
    .is_err());
    assert!(validate_identity_oauth_resolved_addrs(
        &reqwest::Url::parse("http://10.0.0.1/token").unwrap(),
        &["10.0.0.1:80".parse().unwrap()],
        IdentityOAuthEndpointPolicy::ExplicitTestLoopback,
    )
    .is_err());
}

#[test]
fn identity_oauth_benchmarking_dns_is_exact_origin_only() {
    let fake = "198.18.75.234:443".parse::<SocketAddr>().unwrap();
    let trusted = reqwest::Url::parse("https://CONNECT.LINUX.DO/oauth2/token").unwrap();
    assert!(identity_oauth_origin_allows_benchmarking_dns(&trusted));
    assert!(validate_identity_oauth_resolved_addrs(
        &trusted,
        &[fake],
        IdentityOAuthEndpointPolicy::PublicHttps,
    )
    .is_ok());

    for raw_url in [
        "https://connect.linux.do:8443/oauth2/token",
        "https://connect.linux.do.evil.test/oauth2/token",
        "http://connect.linux.do/oauth2/token",
        "https://oauth.example.test/token",
    ] {
        let url = reqwest::Url::parse(raw_url).unwrap();
        assert!(!identity_oauth_origin_allows_benchmarking_dns(&url));
        assert!(validate_identity_oauth_resolved_addrs(
            &url,
            &[fake],
            IdentityOAuthEndpointPolicy::PublicHttps,
        )
        .is_err());
    }

    let mixed = [fake, "127.0.0.1:443".parse::<SocketAddr>().unwrap()];
    assert!(validate_identity_oauth_resolved_addrs(
        &trusted,
        &mixed,
        IdentityOAuthEndpointPolicy::PublicHttps,
    )
    .is_err());
}

#[test]
fn test_loopback_policy_requires_a_registered_loopback_origin_and_path() {
    let app = crate::AppState::new()
        .expect("gateway state should build")
        .with_provider_oauth_token_url_for_tests("codex", "http://127.0.0.1:32123/oauth")
        .with_provider_oauth_token_url_for_tests("bad", "http://10.0.0.1/token");

    assert_eq!(
        identity_oauth_endpoint_policy(&app, "http://127.0.0.1:32123/oauth/token"),
        IdentityOAuthEndpointPolicy::ExplicitTestLoopback
    );
    assert_eq!(
        identity_oauth_endpoint_policy(&app, "http://127.0.0.1:32123/oauth2/token"),
        IdentityOAuthEndpointPolicy::PublicHttps
    );
    assert_eq!(
        identity_oauth_endpoint_policy(&app, "http://127.0.0.1:32124/oauth/token"),
        IdentityOAuthEndpointPolicy::PublicHttps
    );
    assert_eq!(
        identity_oauth_endpoint_policy(&app, "http://10.0.0.1/token"),
        IdentityOAuthEndpointPolicy::PublicHttps
    );
}

#[test]
fn identity_oauth_disables_redirects_for_direct_and_tunnel_requests() {
    assert_eq!(
        format!("{:?}", identity_oauth_redirect_policy()),
        "Policy(None)"
    );

    let tunnel = ProxySnapshot {
        enabled: Some(true),
        mode: Some("tunnel".to_string()),
        node_id: Some("node-1".to_string()),
        ..ProxySnapshot::default()
    };
    assert!(identity_oauth_route(OAuthNetworkPolicy::DirectOrSystemProxy, Some(&tunnel)).is_err());
    let plan = oauth_execution_plan(identity_request(None), true);
    assert_eq!(
        plan.headers
            .get(EXECUTION_REQUEST_FOLLOW_REDIRECTS_HEADER)
            .map(String::as_str),
        Some("false")
    );
    assert_eq!(
        crate::execution::runtime::transport::execution_plan_response_body_limit_bytes(&plan),
        super::OAUTH_RESPONSE_BODY_LIMIT_BYTES
    );
}

#[test]
fn identity_oauth_rejects_forward_proxy_snapshots() {
    let proxy = ProxySnapshot {
        enabled: Some(true),
        mode: Some("http".to_string()),
        url: Some("http://proxy.example.test:8080".to_string()),
        ..ProxySnapshot::default()
    };

    assert!(identity_oauth_route(OAuthNetworkPolicy::DirectOrSystemProxy, Some(&proxy)).is_err());
    assert_eq!(
        identity_oauth_route(OAuthNetworkPolicy::DirectOrSystemProxy, None).unwrap(),
        IdentityOAuthRoute::Direct
    );
}

#[test]
fn identity_oauth_rejects_enabled_tunnel_even_when_node_id_is_present() {
    let proxy = ProxySnapshot {
        enabled: Some(true),
        mode: Some("tunnel".to_string()),
        node_id: Some("node-1".to_string()),
        ..ProxySnapshot::default()
    };
    assert!(identity_oauth_route(OAuthNetworkPolicy::DirectOrSystemProxy, Some(&proxy)).is_err());
}

#[test]
fn oauth_response_decoder_rejects_decompression_bombs() {
    let payload = b"123456789";
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(payload)
        .expect("gzip payload should write");
    let encoded = encoder.finish().expect("gzip payload should finish");

    let error = decode_response_bytes_with_limit(&encoded, Some("gzip"), 8)
        .expect_err("decoded OAuth body above the limit must fail closed");

    assert!(error.to_string().contains("exceeds"));
}

#[test]
fn oauth_execution_body_rejects_oversized_base64_before_decode() {
    let encoded_limit = crate::execution::runtime::transport::maximum_base64_len_for_decoded_limit(
        super::OAUTH_RESPONSE_BODY_LIMIT_BYTES,
    );
    let body = ResponseBody {
        json_body: None,
        body_bytes_b64: Some("A".repeat(encoded_limit + 1)),
    };

    assert!(execution_body_bytes(&BTreeMap::new(), &body).is_none());
}
