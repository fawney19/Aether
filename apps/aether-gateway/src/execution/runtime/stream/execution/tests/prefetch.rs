use super::*;

#[test]
fn skips_prefetch_for_same_format_passthrough_streams_without_content_type() {
    assert!(should_skip_direct_finalize_prefetch(
        Some("claude_cli_sync_finalize"),
        None,
        "claude:messages",
        "claude:messages",
        false,
        false,
        false,
    ));
}

#[test]
fn keeps_prefetch_for_same_format_json_streams() {
    assert!(!should_skip_direct_finalize_prefetch(
        Some("claude_cli_sync_finalize"),
        Some("application/json"),
        "claude:messages",
        "claude:messages",
        false,
        false,
        false,
    ));
}

#[test]
fn declared_stream_response_headers_are_normalized_without_body_inspection() {
    let mut headers = BTreeMap::from([
        (
            "Content-Type".to_string(),
            "Application/Octet-Stream; charset=binary".to_string(),
        ),
        ("Content-Encoding".to_string(), "identity".to_string()),
        ("x-upstream-header".to_string(), "preserved".to_string()),
    ]);
    assert!(should_normalize_declared_stream_response_headers(
        OPENAI_CHAT_STREAM_PLAN_KIND,
        200,
        &headers,
        Some(&json!({"upstream_is_stream": true})),
    ));
    headers.insert("Content-Length".to_string(), "4096".to_string());
    normalize_declared_stream_response_headers(&mut headers);

    assert_eq!(
        headers.get("content-type").map(String::as_str),
        Some("text/event-stream")
    );
    assert!(!headers
        .keys()
        .any(|name| name.eq_ignore_ascii_case("content-encoding")));
    assert!(!headers
        .keys()
        .any(|name| name.eq_ignore_ascii_case("content-length")));
    assert_eq!(
        headers.get("x-upstream-header").map(String::as_str),
        Some("preserved")
    );
}

#[test]
fn declared_stream_header_normalization_requires_success_and_stream_context() {
    let headers = BTreeMap::from([(
        "content-type".to_string(),
        "application/octet-stream".to_string(),
    )]);
    assert!(!should_normalize_declared_stream_response_headers(
        OPENAI_CHAT_STREAM_PLAN_KIND,
        500,
        &headers,
        Some(&json!({"upstream_is_stream": true})),
    ));
    assert!(!should_normalize_declared_stream_response_headers(
        OPENAI_CHAT_STREAM_PLAN_KIND,
        200,
        &headers,
        Some(&json!({"upstream_is_stream": false})),
    ));
    assert!(!should_normalize_declared_stream_response_headers(
        OPENAI_CHAT_STREAM_PLAN_KIND,
        200,
        &BTreeMap::from([("content-type".to_string(), "text/event-stream".to_string(),)]),
        Some(&json!({"upstream_is_stream": true})),
    ));
    assert!(!should_normalize_declared_stream_response_headers(
        OPENAI_CHAT_STREAM_PLAN_KIND,
        200,
        &BTreeMap::from([("content-type".to_string(), "application/json".to_string(),)]),
        Some(&json!({"upstream_is_stream": true})),
    ));
    assert!(!should_normalize_declared_stream_response_headers(
        OPENAI_CHAT_STREAM_PLAN_KIND,
        200,
        &BTreeMap::from([("content-type".to_string(), "text/plain".to_string(),)]),
        Some(&json!({"upstream_is_stream": true})),
    ));
    assert!(!should_normalize_declared_stream_response_headers(
        OPENAI_CHAT_STREAM_PLAN_KIND,
        200,
        &BTreeMap::from([
            (
                "content-type".to_string(),
                "application/octet-stream".to_string(),
            ),
            ("content-encoding".to_string(), "gzip".to_string()),
        ]),
        Some(&json!({"upstream_is_stream": true})),
    ));
    assert!(!should_normalize_declared_stream_response_headers(
        OPENAI_CHAT_STREAM_PLAN_KIND,
        200,
        &BTreeMap::from([
            (
                "content-type".to_string(),
                "application/octet-stream".to_string(),
            ),
            ("content-length".to_string(), "128".to_string()),
        ]),
        Some(&json!({"upstream_is_stream": true})),
    ));
    assert!(!should_normalize_declared_stream_response_headers(
        GEMINI_FILES_DOWNLOAD_PLAN_KIND,
        200,
        &headers,
        Some(&json!({"upstream_is_stream": true})),
    ));
}

#[test]
fn keeps_prefetch_for_event_streams_even_when_cross_format_or_rewritten() {
    assert!(!should_skip_direct_finalize_prefetch(
        Some("claude_cli_sync_finalize"),
        Some("text/event-stream"),
        "openai:chat",
        "claude:messages",
        false,
        true,
        false,
    ));
}

#[test]
fn cyber_failover_setting_forces_prefetch_for_event_streams() {
    assert!(!should_skip_direct_finalize_prefetch(
        Some("openai_responses_sync_finalize"),
        Some("text/event-stream"),
        "openai:responses",
        "openai:responses",
        false,
        false,
        true,
    ));
}

#[test]
fn cyber_prefetch_waits_through_response_setup_until_output() {
    assert!(!prefetched_openai_responses_body_has_output_boundary(
        b"event: response.created\ndata: {\"type\":\"response.created\"}\n\n"
    ));
    assert!(prefetched_openai_responses_body_has_output_boundary(
            b"event: response.created\ndata: {\"type\":\"response.created\"}\n\nevent: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"hi\"}\n\n"
        ));
}

#[test]
fn skips_success_failover_probe_for_event_streams() {
    assert!(!should_probe_success_failover_before_stream(
        &BTreeMap::from([(
            "content-type".to_string(),
            "text/event-stream; charset=utf-8".to_string(),
        )])
    ));
    assert!(should_probe_success_failover_before_stream(
        &BTreeMap::from([("content-type".to_string(), "application/json".to_string(),)])
    ));
}

#[test]
fn limits_prefetch_for_openai_image_and_rewritten_streams() {
    assert!(should_limit_direct_finalize_prefetch(
        "openai_image_stream",
        false
    ));
    assert!(should_limit_direct_finalize_prefetch(
        "openai_chat_stream",
        true
    ));
    assert!(!should_limit_direct_finalize_prefetch(
        "openai_chat_stream",
        false
    ));
}

#[test]
fn direct_passthrough_mode_defaults_inline_and_accepts_legacy() {
    assert_eq!(
        parse_direct_passthrough_mode(""),
        DirectPassthroughMode::Inline
    );
    assert_eq!(
        parse_direct_passthrough_mode("inline"),
        DirectPassthroughMode::Inline
    );
    assert_eq!(
        parse_direct_passthrough_mode("legacy"),
        DirectPassthroughMode::Legacy
    );
    assert_eq!(
        parse_direct_passthrough_mode("mpsc"),
        DirectPassthroughMode::Legacy
    );
}
