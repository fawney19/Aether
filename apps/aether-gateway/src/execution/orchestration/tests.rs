use super::mask_trace_header_value;

#[test]
fn sensitive_header_masking_is_safe_for_unicode_values() {
    let masked = mask_trace_header_value("authorization", "令牌值-абвгдеж");
    assert!(masked.starts_with("令牌值-"));
    assert!(masked.contains("****"));
    assert!(masked.ends_with("гдеж"));
}

#[test]
fn sensitive_header_masking_preserves_ascii_shape() {
    assert_eq!(
        mask_trace_header_value("x-api-key", "abcdefghijk"),
        "abcd****hijk"
    );
}
