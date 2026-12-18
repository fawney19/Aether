use super::{
    provider_preserves_claude_thinking_signatures,
    sanitize_claude_request_redacted_thinking_for_deepseek,
    sanitize_claude_request_thinking_signatures_for_non_native,
};
use serde_json::json;

#[test]
fn sanitizes_historical_claude_thinking_for_non_native_relays() {
    let mut body = json!({
        "model": "claude-opus-4-1",
        "messages": [{
            "role": "assistant",
            "content": [
                {
                    "type": "thinking",
                    "thinking": "I should keep this short.",
                    "signature": "sig_123"
                },
                {
                    "type": "redacted_thinking",
                    "data": "opaque"
                },
                {
                    "type": "text",
                    "text": "Done."
                }
            ]
        }]
    });

    assert!(sanitize_claude_request_thinking_signatures_for_non_native(
        &mut body
    ));
    assert_eq!(body["messages"][0]["content"][0]["type"], json!("text"));
    assert_eq!(
        body["messages"][0]["content"][0]["text"],
        json!("I should keep this short.")
    );
    assert_eq!(body["messages"][0]["content"].as_array().unwrap().len(), 2);
    assert_eq!(body["messages"][0]["content"][1]["text"], json!("Done."));
}

#[test]
fn inserts_placeholder_when_only_redacted_thinking_would_remain() {
    let mut body = json!({
        "model": "claude-opus-4-1",
        "messages": [{
            "role": "assistant",
            "content": [{
                "type": "redacted_thinking",
                "data": "opaque"
            }]
        }]
    });

    assert!(sanitize_claude_request_thinking_signatures_for_non_native(
        &mut body
    ));
    assert_eq!(body["messages"][0]["content"][0]["type"], json!("text"));
    assert_eq!(
        body["messages"][0]["content"][0]["text"],
        json!("Previous thinking omitted.")
    );
}

#[test]
fn deepseek_sanitizer_preserves_plain_thinking_but_removes_redacted() {
    let mut body = json!({
        "model": "claude-opus-4-1",
        "messages": [{
            "role": "assistant",
            "content": [
                {
                    "type": "thinking",
                    "thinking": "I should keep this short.",
                    "signature": "sig_123"
                },
                {
                    "type": "redacted_thinking",
                    "data": "opaque"
                },
                {
                    "type": "text",
                    "text": "Done."
                }
            ]
        }]
    });

    assert!(sanitize_claude_request_redacted_thinking_for_deepseek(
        &mut body
    ));
    assert_eq!(body["messages"][0]["content"].as_array().unwrap().len(), 2);
    assert_eq!(body["messages"][0]["content"][0]["type"], json!("thinking"));
    assert_eq!(
        body["messages"][0]["content"][0]["thinking"],
        json!("I should keep this short.")
    );
    assert_eq!(
        body["messages"][0]["content"][0]["signature"],
        json!("sig_123")
    );
    assert_eq!(body["messages"][0]["content"][1]["text"], json!("Done."));
}

#[test]
fn official_claude_providers_preserve_thinking_signatures() {
    assert!(provider_preserves_claude_thinking_signatures(
        "anthropic",
        "https://relay.example.com"
    ));
    assert!(provider_preserves_claude_thinking_signatures(
        "custom",
        "https://api.anthropic.com"
    ));
    assert!(provider_preserves_claude_thinking_signatures(
        "aws",
        "https://bedrock-runtime.us-east-1.amazonaws.com"
    ));
    assert!(provider_preserves_claude_thinking_signatures(
        "amazon_bedrock",
        "https://relay.example.com"
    ));
    assert!(!provider_preserves_claude_thinking_signatures(
        "deepseek",
        "https://relay.example.com"
    ));
    assert!(!provider_preserves_claude_thinking_signatures(
        "custom",
        "https://api.deepseek.com"
    ));
    assert!(!provider_preserves_claude_thinking_signatures(
        "openai",
        "https://relay.example.com"
    ));
}
