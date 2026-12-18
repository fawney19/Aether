use super::*;
use serde_json::json;

#[test]
fn antigravity_responses_route_preserves_tool_schema_without_changing_public_gemini() {
    let schema = json!({"type": "object", "properties": {"mode": {"const": "fast"}}});
    let input = json!({"model": "client", "input": "hi",
            "tools": [{"type": "function", "name": "probe", "parameters": schema}]});
    for provider in ["antigravity", "gemini"] {
        let output =
            build_cross_format_openai_responses_request_body_with_codex_model_capabilities(
                &input,
                "claude-test",
                "openai:responses",
                "gemini:generate_content",
                true,
                false,
                provider,
                None,
                &http::HeaderMap::new(),
                Some("antigravity-schema-test"),
                None,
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
