use super::{
    api_key_placeholder_display_with_prefix, configured_api_key_prefix_from_lookup,
    generate_gateway_api_key_plaintext_with_prefix, generate_gateway_secret_plaintext,
    masked_gateway_api_key_display, masked_secret_display,
};

#[test]
fn defaults_api_key_prefix_to_sk() {
    assert_eq!(
        configured_api_key_prefix_from_lookup(|_| None),
        "sk".to_string()
    );
}

#[test]
fn normalizes_api_key_prefix_whitespace_and_trailing_dash() {
    assert_eq!(
        configured_api_key_prefix_from_lookup(|_| Some("  ak-  ".to_string())),
        "ak".to_string()
    );
}

#[test]
fn generates_plaintext_api_key_with_configured_prefix() {
    let value = generate_gateway_api_key_plaintext_with_prefix("ak");
    assert!(value.starts_with("ak-"));
    assert_eq!(value.len(), 3 + 32);
    assert!(value
        .trim_start_matches("ak-")
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric()));
}

#[test]
fn generates_plaintext_secret_with_custom_separator() {
    let value = generate_gateway_secret_plaintext("ae", "-");
    assert!(value.starts_with("ae-"));
    assert_eq!(value.len(), 3 + 32);
    assert!(value
        .trim_start_matches("ae-")
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric()));
}

#[test]
fn uses_configured_prefix_in_placeholder_display() {
    assert_eq!(
        api_key_placeholder_display_with_prefix("ak"),
        "ak-****".to_string()
    );
}

#[test]
fn masks_plaintext_api_key_without_changing_prefix() {
    assert_eq!(
        masked_gateway_api_key_display(Some("ak-1234567890abcdef")),
        "ak-12...cdef".to_string()
    );
}

#[test]
fn masking_never_discloses_an_entire_short_or_unicode_secret() {
    for secret in ["abc", "sk-short", "测试密钥一二三"] {
        let masked = masked_secret_display(secret, 10, 4, "...");
        assert_ne!(masked, secret);
        assert!(!masked.contains(secret));
        assert!(masked.contains('*') || masked.contains("..."));
    }
}
