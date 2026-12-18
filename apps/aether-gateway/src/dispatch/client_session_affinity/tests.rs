use super::{
    client_session_affinity_from_api_request, client_session_affinity_from_report_context_value,
    client_session_affinity_from_request, client_session_affinity_report_context_value,
    client_session_scope_from_request, codex_request_signals_from_request,
    ClientSessionSignalSource, AETHER_AGENT_ID_HEADER, AETHER_SESSION_ID_HEADER,
};
use aether_scheduling_selection::ClientSessionAffinity;
use http::{HeaderMap, HeaderName, HeaderValue};
use serde_json::json;

fn request_headers(values: &[(&str, &str)]) -> HeaderMap {
    values
        .iter()
        .map(|(name, value)| {
            (
                HeaderName::from_bytes(name.as_bytes()).expect("valid test header name"),
                HeaderValue::from_bytes(value.as_bytes()).expect("valid test header value"),
            )
        })
        .collect()
}

#[test]
fn unknown_adapter_extracts_body_session_and_agent() {
    let body = json!({
        "metadata": {
            "session_id": "session-1",
            "agent_id": "planner"
        }
    });

    let affinity = client_session_affinity_from_request(&HeaderMap::new(), Some(&body))
        .expect("affinity should build");

    assert_eq!(affinity.client_family.as_deref(), Some("unknown"));
    assert_eq!(
        affinity.session_key.as_deref(),
        Some("session=session-1;agent=planner")
    );
}

#[test]
fn explicit_aether_headers_win_over_body_session() {
    let mut headers = HeaderMap::new();
    headers.insert(
        AETHER_SESSION_ID_HEADER,
        HeaderValue::from_static("root-session"),
    );
    headers.insert(AETHER_AGENT_ID_HEADER, HeaderValue::from_static("coder"));
    headers.insert(
        http::header::USER_AGENT,
        HeaderValue::from_static("OpenCode/1.0"),
    );
    let body = json!({"session_id": "body-session"});

    let affinity =
        client_session_affinity_from_request(&headers, Some(&body)).expect("affinity should build");

    assert_eq!(affinity.client_family.as_deref(), Some("opencode"));
    assert_eq!(
        affinity.session_key.as_deref(),
        Some("session=root-session;agent=coder")
    );
}

#[test]
fn codex_adapter_extracts_header_session() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::USER_AGENT,
        HeaderValue::from_static("codex_cli_rs/0.144.1"),
    );
    headers.insert("session-id", HeaderValue::from_static("codex-session"));
    headers.insert("thread-id", HeaderValue::from_static("codex-thread"));

    let affinity =
        client_session_affinity_from_request(&headers, None).expect("affinity should build");

    assert_eq!(affinity.client_family.as_deref(), Some("codex"));
    assert_eq!(
        affinity.session_key.as_deref(),
        Some("session=codex-session")
    );
}

#[test]
fn codex_adapter_uses_body_session_instead_of_request_id() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::USER_AGENT,
        HeaderValue::from_static("codex_cli_rs/0.144.1"),
    );
    headers.insert(
        "x-client-request-id",
        HeaderValue::from_static("request-only-id"),
    );
    headers.insert("chatgpt-account-id", HeaderValue::from_static("account-1"));
    let body = json!({
        "prompt_cache_key": "prompt-session-1"
    });

    let scope = client_session_scope_from_request(&headers, Some(&body))
        .expect("session scope should build");
    let affinity = scope
        .scheduler_affinity()
        .expect("scheduler affinity should build");

    assert_eq!(scope.client_family, "codex");
    assert_eq!(scope.source, ClientSessionSignalSource::Body);
    assert_eq!(scope.session_id, "prompt-session-1");
    assert_eq!(scope.account_hint.as_deref(), Some("account-1"));
    assert_eq!(affinity.client_family.as_deref(), Some("codex"));
    assert_eq!(
        affinity.session_key.as_deref(),
        Some("account=account-1;session=prompt-session-1")
    );
}

#[test]
fn codex_request_signals_apply_session_precedence() {
    let cases = vec![
        (
            request_headers(&[
                (AETHER_SESSION_ID_HEADER, "aether-session"),
                ("session-id", "header-session"),
            ]),
            json!({"client_metadata": {"session_id": "body-session"}}),
            "aether-session",
            ClientSessionSignalSource::ExplicitAetherHeader,
        ),
        (
            request_headers(&[
                ("session-id", "header-session"),
                ("thread-id", "header-thread"),
                ("session_id", "header-session-underscore"),
                ("conversation_id", "header-conversation"),
            ]),
            json!({"client_metadata": {"session_id": "body-session"}}),
            "header-session",
            ClientSessionSignalSource::Header,
        ),
        (
            request_headers(&[
                ("thread-id", "header-thread"),
                ("session_id", "header-session-underscore"),
                ("conversation_id", "header-conversation"),
            ]),
            json!({"client_metadata": {"session_id": "body-session"}}),
            "header-thread",
            ClientSessionSignalSource::Header,
        ),
        (
            request_headers(&[
                ("session_id", "header-session-underscore"),
                ("conversation_id", "header-conversation"),
            ]),
            json!({"client_metadata": {"session_id": "body-session"}}),
            "header-session-underscore",
            ClientSessionSignalSource::Header,
        ),
        (
            request_headers(&[("conversation_id", "header-conversation")]),
            json!({"client_metadata": {"session_id": "body-session"}}),
            "header-conversation",
            ClientSessionSignalSource::Header,
        ),
        (
            HeaderMap::new(),
            json!({
                "prompt_cache_key": "prompt-cache",
                "client_metadata": {
                    "session_id": "body-session",
                    "thread_id": "body-thread",
                    "x-codex-turn-metadata": {
                        "session_id": "nested-session",
                        "thread_id": "nested-thread"
                    }
                }
            }),
            "body-session",
            ClientSessionSignalSource::Body,
        ),
        (
            HeaderMap::new(),
            json!({
                "prompt_cache_key": "prompt-cache",
                "client_metadata": {
                    "thread_id": "body-thread",
                    "x-codex-turn-metadata": {"session_id": "nested-session"}
                }
            }),
            "body-thread",
            ClientSessionSignalSource::Body,
        ),
        (
            HeaderMap::new(),
            json!({
                "prompt_cache_key": "prompt-cache",
                "client_metadata": {
                    "x-codex-turn-metadata": {
                        "session_id": "nested-session",
                        "thread_id": "nested-thread"
                    }
                }
            }),
            "nested-session",
            ClientSessionSignalSource::Body,
        ),
        (
            HeaderMap::new(),
            json!({
                "prompt_cache_key": "prompt-cache",
                "client_metadata": {
                    "x-codex-turn-metadata": json!({
                        "thread_id": "nested-thread"
                    }).to_string()
                }
            }),
            "nested-thread",
            ClientSessionSignalSource::Body,
        ),
        (
            HeaderMap::new(),
            json!({
                "prompt_cache_key": "prompt-cache",
                "conversation_id": "generic-conversation"
            }),
            "prompt-cache",
            ClientSessionSignalSource::Body,
        ),
        (
            HeaderMap::new(),
            json!({"metadata": {"session_id": "generic-session"}}),
            "generic-session",
            ClientSessionSignalSource::Body,
        ),
    ];

    for (headers, body, expected_session_id, expected_source) in cases {
        let signals = codex_request_signals_from_request(&headers, Some(&body));
        assert_eq!(signals.session_id.as_deref(), Some(expected_session_id));

        let mut codex_headers = headers;
        codex_headers.insert(
            http::header::USER_AGENT,
            HeaderValue::from_static("codex_cli_rs/0.144.1"),
        );
        let scope = client_session_scope_from_request(&codex_headers, Some(&body))
            .expect("Codex scope should reuse the native signal precedence");
        assert_eq!(scope.client_family, "codex");
        assert_eq!(scope.session_id, expected_session_id);
        assert_eq!(scope.source, expected_source);
    }
}

#[test]
fn codex_request_signals_extract_thread_and_prompt_cache_independently() {
    let body = json!({
        "prompt_cache_key": "prompt-cache",
        "client_metadata": {
            "thread_id": "body-thread",
            "x-codex-turn-metadata": {"thread_id": "nested-thread"}
        }
    });
    let headers = request_headers(&[("thread-id", "header-thread")]);
    let header_signals = codex_request_signals_from_request(&headers, Some(&body));
    assert_eq!(header_signals.thread_id.as_deref(), Some("header-thread"));
    assert_eq!(
        header_signals.prompt_cache_key.as_deref(),
        Some("prompt-cache")
    );

    let body_signals = codex_request_signals_from_request(&HeaderMap::new(), Some(&body));
    assert_eq!(body_signals.thread_id.as_deref(), Some("body-thread"));

    let nested_body = json!({
        "client_metadata": {
            "x-codex-turn-metadata": json!({
                "thread_id": "nested-thread"
            }).to_string()
        }
    });
    let nested_signals = codex_request_signals_from_request(&HeaderMap::new(), Some(&nested_body));
    assert_eq!(nested_signals.thread_id.as_deref(), Some("nested-thread"));

    let session_only_body = json!({"client_metadata": {"session_id": "body-session"}});
    let session_only_signals =
        codex_request_signals_from_request(&HeaderMap::new(), Some(&session_only_body));
    assert_eq!(
        session_only_signals.thread_id.as_deref(),
        Some("body-session")
    );
}

#[test]
fn codex_request_signals_use_live_session_header() {
    let headers = request_headers(&[("x-session-id", "live-session")]);
    let signals = codex_request_signals_from_request(&headers, None);

    assert_eq!(signals.session_id.as_deref(), Some("live-session"));
    assert_eq!(signals.thread_id.as_deref(), Some("live-session"));
}

#[test]
fn codex_request_signals_prefer_responses_session_header_over_live_session_header() {
    let headers = request_headers(&[
        ("session-id", "responses-session"),
        ("x-session-id", "live-session"),
    ]);
    let signals = codex_request_signals_from_request(&headers, None);

    assert_eq!(signals.session_id.as_deref(), Some("responses-session"));
    assert_eq!(signals.thread_id.as_deref(), Some("responses-session"));
}

#[test]
fn codex_request_signals_apply_turn_precedence() {
    let headers = request_headers(&[("x-codex-turn-metadata", r#"{"turn_id":"header-turn"}"#)]);
    let direct_body = json!({
        "turn_id": "top-level-turn",
        "client_metadata": {
            "turn_id": "body-turn",
            "x-codex-turn-metadata": {"turn_id": "nested-turn"}
        }
    });
    assert_eq!(
        codex_request_signals_from_request(&headers, Some(&direct_body))
            .turn_id
            .as_deref(),
        Some("body-turn")
    );

    let nested_object_body = json!({
        "turn_id": "top-level-turn",
        "client_metadata": {
            "x-codex-turn-metadata": {"turn_id": "nested-object-turn"}
        }
    });
    assert_eq!(
        codex_request_signals_from_request(&headers, Some(&nested_object_body))
            .turn_id
            .as_deref(),
        Some("nested-object-turn")
    );

    let nested_string_body = json!({
        "turn_id": "top-level-turn",
        "client_metadata": {
            "x-codex-turn-metadata": json!({
                "turn_id": "nested-string-turn"
            }).to_string()
        }
    });
    assert_eq!(
        codex_request_signals_from_request(&headers, Some(&nested_string_body))
            .turn_id
            .as_deref(),
        Some("nested-string-turn")
    );

    let top_level_body = json!({
        "turn_id": "top-level-turn",
        "client_metadata": {"x-codex-turn-metadata": "not-json"}
    });
    assert_eq!(
        codex_request_signals_from_request(&headers, Some(&top_level_body))
            .turn_id
            .as_deref(),
        Some("top-level-turn")
    );
    assert_eq!(
        codex_request_signals_from_request(&headers, None)
            .turn_id
            .as_deref(),
        Some("header-turn")
    );
}

#[test]
fn codex_request_signals_ignore_client_request_id() {
    let headers = request_headers(&[("x-client-request-id", "request-only-id")]);
    let signals = codex_request_signals_from_request(&headers, Some(&json!({"model": "gpt-5"})));

    assert_eq!(signals, super::CodexRequestSignals::default());
}

#[test]
fn report_context_round_trips_normalized_session_affinity() {
    let affinity = ClientSessionAffinity::new(
        Some("codex".to_string()),
        Some("account=account-1;session=session-1".to_string()),
    );

    let value = client_session_affinity_report_context_value(&affinity)
        .expect("report context value should build");
    let parsed = client_session_affinity_from_report_context_value(Some(&value))
        .expect("report context value should parse");

    assert_eq!(parsed, affinity);
}

#[test]
fn claude_code_adapter_extracts_session_header() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::USER_AGENT,
        HeaderValue::from_static("Claude-Code/1.0"),
    );
    headers.insert(
        "x-claude-code-session-id",
        HeaderValue::from_static("claude-session"),
    );

    let affinity =
        client_session_affinity_from_request(&headers, None).expect("affinity should build");

    assert_eq!(affinity.client_family.as_deref(), Some("claude_code"));
    assert_eq!(
        affinity.session_key.as_deref(),
        Some("session=claude-session")
    );
}

#[test]
fn claude_code_adapter_extracts_metadata_user_session() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::USER_AGENT,
        HeaderValue::from_static("Claude-Code/1.0"),
    );
    let body = json!({
        "metadata": {
            "user_id": "user-1_session_claude-real-session"
        }
    });

    let scope = client_session_scope_from_request(&headers, Some(&body))
        .expect("session scope should build");
    let affinity = scope
        .scheduler_affinity()
        .expect("scheduler affinity should build");

    assert_eq!(scope.client_family, "claude_code");
    assert_eq!(scope.source, ClientSessionSignalSource::Body);
    assert_eq!(scope.session_id, "claude-real-session");
    assert_eq!(affinity.client_family.as_deref(), Some("claude_code"));
    assert_eq!(
        affinity.session_key.as_deref(),
        Some("session=claude-real-session")
    );
}

#[test]
fn detected_client_family_is_kept_for_generic_body_signal() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::USER_AGENT,
        HeaderValue::from_static("OpenCode/0.9"),
    );
    let body = json!({
        "metadata": {
            "session_id": "body-session",
            "agent_id": "body-agent"
        }
    });

    let scope = client_session_scope_from_request(&headers, Some(&body))
        .expect("session scope should build");
    let affinity = scope
        .scheduler_affinity()
        .expect("scheduler affinity should build");

    assert_eq!(scope.client_family, "opencode");
    assert_eq!(scope.source, ClientSessionSignalSource::Body);
    assert_eq!(scope.session_id, "body-session");
    assert_eq!(scope.agent_id.as_deref(), Some("body-agent"));
    assert_eq!(affinity.client_family.as_deref(), Some("opencode"));
    assert_eq!(
        affinity.session_key.as_deref(),
        Some("session=body-session;agent=body-agent")
    );
}

#[test]
fn opencode_adapter_keeps_agent_dimension() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::USER_AGENT,
        HeaderValue::from_static("OpenCode/0.9"),
    );
    headers.insert(
        "x-opencode-session-id",
        HeaderValue::from_static("oc-session"),
    );
    headers.insert("x-opencode-agent-id", HeaderValue::from_static("reviewer"));

    let affinity =
        client_session_affinity_from_request(&headers, None).expect("affinity should build");

    assert_eq!(affinity.client_family.as_deref(), Some("opencode"));
    assert_eq!(
        affinity.session_key.as_deref(),
        Some("session=oc-session;agent=reviewer")
    );
}

#[test]
fn qwen_code_detection_keeps_body_session() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::USER_AGENT,
        HeaderValue::from_static("QwenCode/0.1.0 (linux; x64)"),
    );
    let body = json!({"conversation_id": "qwen-session"});

    let scope = client_session_scope_from_request(&headers, Some(&body))
        .expect("session scope should build");

    assert_eq!(scope.client_family, "qwen_code");
    assert_eq!(scope.session_id, "qwen-session");
}

#[test]
fn roo_code_detection_uses_originator_and_session_header() {
    let mut headers = HeaderMap::new();
    headers.insert("originator", HeaderValue::from_static("roo-code"));
    headers.insert("session_id", HeaderValue::from_static("roo-session"));

    let scope =
        client_session_scope_from_request(&headers, None).expect("session scope should build");

    assert_eq!(scope.client_family, "roo_code");
    assert_eq!(scope.session_id, "roo-session");
}

#[test]
fn unknown_user_agent_with_session_header_stays_unknown() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::USER_AGENT,
        HeaderValue::from_static("CustomClient/1.0"),
    );
    headers.insert("session_id", HeaderValue::from_static("custom-session"));

    let scope =
        client_session_scope_from_request(&headers, None).expect("session scope should build");

    assert_eq!(scope.client_family, "unknown");
    assert_eq!(scope.session_id, "custom-session");
}

#[test]
fn vscode_copilot_user_agent_is_not_cherrystudio_by_itself() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::USER_AGENT,
        HeaderValue::from_static("Visual Studio Code (desktop) GithubCopilot/1.155.0"),
    );
    headers.insert("session_id", HeaderValue::from_static("vscode-session"));

    let scope =
        client_session_scope_from_request(&headers, None).expect("session scope should build");

    assert_eq!(scope.client_family, "unknown");
    assert_eq!(scope.session_id, "vscode-session");
}

#[test]
fn sdk_detection_uses_user_agent_before_stainless_fallback() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::USER_AGENT,
        HeaderValue::from_static("OpenAI/JS 6.0.0"),
    );
    headers.insert("x-stainless-lang", HeaderValue::from_static("js"));
    let body = json!({"metadata": {"session_id": "sdk-session"}});

    let scope = client_session_scope_from_request(&headers, Some(&body))
        .expect("session scope should build");

    assert_eq!(scope.client_family, "openai_js_sdk");
    assert_eq!(scope.session_id, "sdk-session");
}

#[test]
fn specific_adapter_wins_over_generic_body_session() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::USER_AGENT,
        HeaderValue::from_static("OpenCode/0.9"),
    );
    headers.insert(
        "x-opencode-session-id",
        HeaderValue::from_static("oc-session"),
    );
    headers.insert("x-opencode-agent-id", HeaderValue::from_static("reviewer"));
    let body = json!({
        "session_id": "body-session",
        "agent_id": "body-agent"
    });

    let affinity =
        client_session_affinity_from_request(&headers, Some(&body)).expect("affinity should build");

    assert_eq!(affinity.client_family.as_deref(), Some("opencode"));
    assert_eq!(
        affinity.session_key.as_deref(),
        Some("session=oc-session;agent=reviewer")
    );
}

#[test]
fn missing_session_signal_returns_none() {
    let headers = HeaderMap::new();
    let body = json!({"model": "gpt-5"});

    assert!(client_session_affinity_from_request(&headers, Some(&body)).is_none());
}

#[test]
fn codex_search_uses_request_id_as_session_affinity() {
    let mut headers = HeaderMap::new();
    headers.insert("chatgpt-account-id", HeaderValue::from_static("account-1"));
    let body = json!({"id": "codex-session-1", "model": "gpt-5.6"});

    let affinity = client_session_affinity_from_api_request("openai:search", &headers, Some(&body))
        .expect("search affinity should build");

    assert_eq!(affinity.client_family.as_deref(), Some("codex"));
    assert_eq!(
        affinity.session_key.as_deref(),
        Some("account=account-1;session=codex-session-1")
    );
}

#[test]
fn top_level_request_id_is_not_a_generic_session_signal() {
    let body = json!({"id": "request-id", "model": "gpt-5.6"});

    assert!(client_session_affinity_from_request(&HeaderMap::new(), Some(&body)).is_none());
}
