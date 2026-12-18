use super::*;
use serde_json::json;

#[test]
fn antigravity_chat_route_preserves_tool_schema_and_alternate_responses_shape() {
    let schema = json!({"type": "object", "properties": {"mode": {"const": "fast"}}});
    let body = json!({"model": "client", "messages": [{"role": "user", "content": "hi"}],
            "tools": [{"type": "function", "function": {"name": "probe", "parameters": schema}}]});
    let responses_body = json!({"model": "client", "input": "hi",
            "tools": [{"type": "function", "name": "probe", "parameters": schema}]});
    for input in [body, responses_body] {
        for provider in ["antigravity", "gemini"] {
            let output = build_cross_format_openai_chat_request_body(
                &input,
                "claude-test",
                provider,
                "gemini:generate_content",
                true,
                false,
                None,
                None,
                &http::HeaderMap::new(),
                false,
                false,
            )
            .unwrap();
            let parameters = &output["tools"][0]["functionDeclarations"][0]["parameters"];
            assert_eq!(parameters == &schema, provider == "antigravity");
            assert!(output.get("stream").is_none());
            assert_eq!(output["contents"][0]["parts"][0]["text"], "hi");
        }
    }
}
