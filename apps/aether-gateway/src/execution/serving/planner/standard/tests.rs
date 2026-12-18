use super::build_standard_request_body;
use serde_json::json;

#[test]
fn builds_openai_chat_request_from_claude_chat_source() {
    let request = json!({
        "model": "claude-3-7-sonnet",
        "system": "You are concise.",
        "messages": [
            {
                "role": "user",
                "content": [{"type": "text", "text": "Hello from Claude"}]
            }
        ],
        "max_tokens": 128
    });

    let converted = build_standard_request_body(
        &request,
        "claude:messages",
        "gpt-5",
        "openai",
        "openai:chat",
        "/v1/messages",
        false,
        None,
        None,
    )
    .expect("claude chat should convert to openai chat");

    assert_eq!(converted["model"], "gpt-5");
    assert_eq!(converted["messages"][0]["role"], "system");
    assert_eq!(converted["messages"][0]["content"], "You are concise.");
    assert_eq!(converted["messages"][1]["role"], "user");
    assert_eq!(converted["messages"][1]["content"], "Hello from Claude");
}

#[test]
fn builds_claude_chat_request_from_gemini_chat_source() {
    let request = json!({
        "systemInstruction": {
            "parts": [{"text": "Be brief."}]
        },
        "contents": [
            {
                "role": "user",
                "parts": [{"text": "Hello from Gemini"}]
            }
        ]
    });

    let converted = build_standard_request_body(
        &request,
        "gemini:generate_content",
        "claude-sonnet-4-5",
        "anthropic",
        "claude:messages",
        "/v1beta/models/gemini-2.5-pro:generateContent",
        false,
        None,
        None,
    )
    .expect("gemini chat should convert to claude chat");

    assert_eq!(converted["model"], "claude-sonnet-4-5");
    assert_eq!(converted["messages"][0]["role"], "user");
    assert!(
        converted["messages"]
            .to_string()
            .contains("Hello from Gemini"),
        "converted claude payload should retain the gemini user text: {converted}"
    );
}

#[test]
fn builds_gemini_cli_request_from_claude_cli_source() {
    let request = json!({
        "model": "claude-sonnet-4-5",
        "messages": [
            {
                "role": "user",
                "content": [{"type": "text", "text": "Need CLI output"}]
            }
        ],
        "max_tokens": 64
    });

    let converted = build_standard_request_body(
        &request,
        "claude:messages",
        "gemini-2.5-pro",
        "google",
        "gemini:generate_content",
        "/v1/messages",
        false,
        None,
        None,
    )
    .expect("claude cli should convert to gemini cli");

    assert_eq!(converted["contents"][0]["role"], "user");
    assert_eq!(
        converted["contents"][0]["parts"][0]["text"],
        "Need CLI output"
    );
}

#[test]
fn builds_openai_responses_request_from_claude_cli_source_with_forced_stream() {
    let request = json!({
        "model": "claude-sonnet-4-5",
        "messages": [
            {
                "role": "user",
                "content": [{"type": "text", "text": "Need OpenAI Responses output"}]
            }
        ],
        "max_tokens": 64
    });

    let converted = build_standard_request_body(
        &request,
        "claude:messages",
        "gpt-5",
        "openai",
        "openai:responses",
        "/v1/messages",
        true,
        None,
        None,
    )
    .expect("claude cli should convert to openai responses");

    assert_eq!(converted["model"], "gpt-5");
    assert_eq!(converted["input"][0]["role"], "user");
    assert_eq!(converted["input"][0]["content"][0]["type"], "input_text");
    assert_eq!(
        converted["input"][0]["content"][0]["text"],
        "Need OpenAI Responses output"
    );
    assert_eq!(converted["stream"], true);
}

#[test]
fn strips_metadata_for_codex_openai_responses_requests() {
    let request = json!({
        "model": "claude-sonnet-4-5",
        "metadata": {"trace_id": "abc"},
        "messages": [{
            "role": "user",
            "content": [{"type": "text", "text": "Need OpenAI Responses output"}]
        }],
        "max_tokens": 64
    });

    let converted = build_standard_request_body(
        &request,
        "claude:messages",
        "gpt-5.4",
        "codex",
        "openai:responses",
        "/v1/messages",
        false,
        None,
        None,
    )
    .expect("claude cli should convert to codex request");

    assert!(converted.get("metadata").is_none());
    assert_eq!(converted["store"], false);
    assert!(converted.get("instructions").is_none());
    assert_eq!(converted["include"], json!(["reasoning.encrypted_content"]));
    assert_eq!(converted["parallel_tool_calls"], true);
    assert_eq!(converted["reasoning"]["effort"], "medium");
    assert_eq!(converted["reasoning"]["summary"], "auto");
}

#[test]
fn strips_store_for_openai_responses_compact_requests() {
    let request = json!({
        "model": "gpt-5",
        "messages": [{
            "role": "user",
            "content": "Hello from OpenAI Chat"
        }],
        "store": true
    });

    let converted = build_standard_request_body(
        &request,
        "openai:chat",
        "gpt-5",
        "openai",
        "openai:responses:compact",
        "/v1/chat/completions",
        false,
        None,
        None,
    )
    .expect("openai chat should convert to openai responses compact");

    assert_eq!(converted["model"], "gpt-5");
    assert!(converted.get("store").is_none());
}
