use super::{parse_claude_cookie_task_request, safe_error_detail, MAX_CLAUDE_COOKIE_TASK_ENTRIES};
use axum::body::{to_bytes, Bytes};
use serde_json::json;

#[test]
fn parses_canonical_and_multiline_cookie_batches_without_retaining_raw_headers() {
    for payload in [
        json!({
            "cookies": [
                "sessionKey=sk-ant-sid01-one",
                "Cookie: theme=dark; sessionKey=sk-ant-sid01-two"
            ],
            "proxy_node_id": "proxy-1"
        }),
        json!({
            "cookie": "sessionKey=sk-ant-sid01-one\n\nCookie: sessionKey=sk-ant-sid01-two",
            "proxyNodeId": "proxy-1"
        }),
    ] {
        let body = Bytes::from(payload.to_string());
        let parsed =
            parse_claude_cookie_task_request(Some(&body)).expect("cookie batch should parse");
        assert_eq!(parsed.entries.len(), 2);
        assert_eq!(parsed.entries[0].as_deref(), Ok("sk-ant-sid01-one"));
        assert_eq!(parsed.entries[1].as_deref(), Ok("sk-ant-sid01-two"));
        assert_eq!(parsed.proxy_node_id.as_deref(), Some("proxy-1"));
    }
}

#[test]
fn keeps_invalid_cookie_lines_as_independent_sanitized_results() {
    let body = Bytes::from(
        json!({
            "cookies": ["foo=bar", "sessionKey=valid", "Cookie: sessionKey=valid"]
        })
        .to_string(),
    );
    let parsed = parse_claude_cookie_task_request(Some(&body)).expect("request should be accepted");
    assert_eq!(parsed.entries.len(), 3);
    assert_eq!(
        parsed.entries[0].as_ref().expect_err("entry should fail"),
        "Cookie 格式无效"
    );
    assert_eq!(parsed.entries[1].as_deref(), Ok("valid"));
    assert_eq!(
        parsed.entries[2].as_ref().expect_err("entry should fail"),
        "Cookie 重复"
    );
}

#[test]
fn accepts_twenty_long_session_keys_above_previous_body_cap() {
    let cookies = (0..MAX_CLAUDE_COOKIE_TASK_ENTRIES)
        .map(|index| {
            let prefix = format!("{index:02}-");
            format!("{prefix}{}", "x".repeat(40 * 1024))
        })
        .collect::<Vec<_>>();
    let body = Bytes::from(json!({"cookies": cookies}).to_string());
    assert!(body.len() > 768 * 1024);
    let parsed =
        parse_claude_cookie_task_request(Some(&body)).expect("large valid batch should parse");
    assert_eq!(parsed.entries.len(), MAX_CLAUDE_COOKIE_TASK_ENTRIES);
    assert!(parsed.entries.iter().all(Result::is_ok));
}

#[tokio::test]
async fn rejects_ambiguous_cookie_batches_without_echoing_secrets() {
    let too_many = vec!["sessionKey=value"; MAX_CLAUDE_COOKIE_TASK_ENTRIES + 1];
    for payload in [
        json!({"cookie": "sessionKey=secret", "cookies": ["sessionKey=other"]}),
        json!({"cookies": too_many}),
        json!({"cookies": []}),
    ] {
        let body = Bytes::from(payload.to_string());
        let response = match parse_claude_cookie_task_request(Some(&body)) {
            Ok(_) => panic!("request should fail"),
            Err(response) => response,
        };
        let response_body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body should read");
        let text = String::from_utf8_lossy(&response_body);
        assert!(!text.contains("secret"));
        assert!(!text.contains("other"));
    }
}

#[test]
fn error_detail_filter_rejects_possible_cookie_or_token_leaks() {
    assert_eq!(safe_error_detail("账号重复"), Some("账号重复"));
    assert!(safe_error_detail("sessionKey=secret").is_none());
    assert!(safe_error_detail("upstream sk-ant-oat01-secret").is_none());
    assert!(safe_error_detail("Cookie: secret").is_none());
}
