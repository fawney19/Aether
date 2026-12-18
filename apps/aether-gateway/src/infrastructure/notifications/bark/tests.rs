use super::{
    bark_request_error_message, bark_response_body_error_message, normalized_bark_server_url,
    render_bark_body, validate_bark_resolved_addresses, validate_bark_transport_policy,
};
use std::net::SocketAddr;

#[test]
fn bark_body_uses_template_when_provided() {
    let rendered = render_bark_body(Some("{title}\n\n{body}"), "告警", "原始正文")
        .expect("template should render");
    assert_eq!(rendered, "告警\n\n原始正文");
}

#[test]
fn bark_body_falls_back_to_markdown_body_for_empty_template() {
    assert_eq!(
        render_bark_body(None, "告警", "原始正文").expect("fallback should render"),
        "原始正文"
    );
    assert_eq!(
        render_bark_body(Some("   "), "告警", "原始正文").expect("fallback should render"),
        "原始正文"
    );
}

#[test]
fn bark_body_rejects_template_expansion_bombs_and_oversized_content() {
    let template = "x".repeat(super::MAX_BARK_TEMPLATE_BYTES + 1);
    assert!(render_bark_body(Some(&template), "告警", "正文").is_err());
    let body = "x".repeat(super::MAX_BARK_BODY_BYTES + 1);
    assert!(render_bark_body(None, "告警", &body).is_err());
}

#[test]
fn bark_server_url_trims_trailing_slashes() {
    assert_eq!(
        normalized_bark_server_url(" https://api.day.app/ ").expect("url should parse"),
        "https://api.day.app"
    );
}

#[test]
fn bark_server_url_rejects_credentials_query_and_fragments() {
    for invalid in [
        "https://user@example.com",
        "https://example.com?target=internal",
        "https://example.com/#fragment",
    ] {
        assert!(normalized_bark_server_url(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn bark_http_transport_requires_explicit_opt_in() {
    let url = url::Url::parse("http://bark.example.com").unwrap();
    assert!(validate_bark_transport_policy(&url, false).is_err());
    assert!(validate_bark_transport_policy(&url, true).is_ok());
}

#[test]
fn bark_private_targets_require_explicit_opt_in() {
    let private = [SocketAddr::from(([127, 0, 0, 1], 443))];
    assert!(validate_bark_resolved_addresses(&private, false, false).is_err());
    assert!(validate_bark_resolved_addresses(&private, true, false).is_ok());
}

#[test]
fn bark_builtin_server_allows_benchmarking_ip_only_with_https_default_port() {
    let fake = [SocketAddr::from(([198, 18, 75, 234], 443))];
    assert!(validate_bark_resolved_addresses(&fake, false, true).is_ok());
    assert!(validate_bark_resolved_addresses(
        &[fake[0], SocketAddr::from(([127, 0, 0, 1], 443))],
        false,
        true,
    )
    .is_err());
    assert!(validate_bark_resolved_addresses(&fake, false, false).is_err());
}

#[tokio::test]
async fn bark_transport_errors_do_not_expose_server_url_or_response_body() {
    let secret = "bark-secret-query";
    let error = reqwest::Client::new()
        .post(format!("ftp://bark.example.test/push?token={secret}"))
        .send()
        .await
        .expect_err("unsupported URL scheme should fail before network I/O");

    let message = bark_request_error_message(&error);
    assert!(!message.contains(secret));
    assert!(!message.contains("bark.example.test"));

    let body_error = aether_http::ResponseBodyReadError::Read(error);
    let message = bark_response_body_error_message(&body_error);
    assert!(!message.contains(secret));
    assert!(!message.contains("bark.example.test"));
}
