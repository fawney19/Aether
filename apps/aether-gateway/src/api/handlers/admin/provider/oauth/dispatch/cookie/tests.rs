use super::{normalize_claude_session_key, parse_claude_cookie_authorize_request};
use axum::body::Bytes;
use serde_json::json;

#[test]
fn normalizes_supported_claude_cookie_inputs() {
    for (input, expected) in [
        ("sk-ant-sid01-raw", "sk-ant-sid01-raw"),
        ("sessionKey=sk-ant-sid01-pair", "sk-ant-sid01-pair"),
        (
            "Cookie: other=value; sessionKey=sk-ant-sid01-header; theme=dark",
            "sk-ant-sid01-header",
        ),
    ] {
        assert_eq!(
            normalize_claude_session_key(input).as_deref(),
            Some(expected)
        );
    }
}

#[test]
fn rejects_ambiguous_or_unsafe_claude_cookie_inputs() {
    for input in [
        "",
        "foo=bar",
        "sessionKey=one; sessionKey=two",
        "sessionKey=value\r\nx-leak: yes",
    ] {
        assert!(
            normalize_claude_session_key(input).is_none(),
            "input={input:?}"
        );
    }
}

#[test]
fn accepts_authorize_body_and_session_key_above_previous_caps() {
    let session_key = "x".repeat(40 * 1024);
    let body = Bytes::from(json!({ "sessionKey": session_key }).to_string());
    assert!(body.len() > 32 * 1024);

    let parsed = parse_claude_cookie_authorize_request(Some(&body))
        .expect("large Cookie authorization payload should parse");
    assert_eq!(parsed.session_key.len(), 40 * 1024);
}
