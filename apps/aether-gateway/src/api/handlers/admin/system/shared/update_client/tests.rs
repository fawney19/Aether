use super::{
    is_trusted_update_host, is_trusted_update_url, update_proxy_host,
    validate_update_resolved_addrs,
};
use std::net::SocketAddr;

#[test]
fn update_url_trust_rejects_credentials_and_untrusted_hosts() {
    for trusted in [
        "https://github.com/fawney19/Aether/releases/download/v1/aether.tar.gz",
        "https://api.github.com/repos/fawney19/Aether/releases",
        "https://objects.githubusercontent.com/github-production-release-asset/test",
        "https://release-assets.githubusercontent.com/github-production-release-asset/test",
    ] {
        assert!(is_trusted_update_url(&url::Url::parse(trusted).unwrap()));
    }
    for untrusted in [
        "http://github.com/fawney19/Aether/releases/download/v1/aether.tar.gz",
        "https://github.com.evil.example/aether.tar.gz",
        "https://user@github.com/aether.tar.gz",
        "https://example.com/aether.tar.gz",
    ] {
        assert!(!is_trusted_update_url(&url::Url::parse(untrusted).unwrap()));
    }
}

#[test]
fn update_dns_rejects_private_or_mixed_target_answers() {
    let public = "8.8.8.8:443".parse::<SocketAddr>().unwrap();
    let private = "127.0.0.1:443".parse::<SocketAddr>().unwrap();

    assert!(validate_update_resolved_addrs(&[public], false, false).is_ok());
    assert!(validate_update_resolved_addrs(&[private], false, false).is_err());
    assert!(validate_update_resolved_addrs(&[public, private], false, false).is_err());
    assert!(validate_update_resolved_addrs(&[private], true, false).is_ok());
    assert!(validate_update_resolved_addrs(&[], false, false).is_err());
}

#[test]
fn update_dns_allows_benchmarking_ip_only_for_trusted_github_hosts() {
    let fake = "198.18.75.234:443".parse::<SocketAddr>().unwrap();
    assert!(validate_update_resolved_addrs(&[fake], false, true).is_ok());
    assert!(
        validate_update_resolved_addrs(&[fake, "127.0.0.1:443".parse().unwrap()], false, true,)
            .is_err()
    );
    assert!(validate_update_resolved_addrs(&[fake], false, false).is_err());
    assert!(is_trusted_update_host("api.github.com"));
    assert!(is_trusted_update_host("foo.objects.githubusercontent.com"));
    assert!(!is_trusted_update_host("github.com.evil.example"));
}

#[test]
fn update_proxy_host_supports_explicit_and_legacy_proxy_urls() {
    assert_eq!(
        update_proxy_host("http://user:secret@proxy.example.test:8080").as_deref(),
        Some("proxy.example.test")
    );
    assert_eq!(
        update_proxy_host("127.0.0.1:7890").as_deref(),
        Some("127.0.0.1")
    );
}
