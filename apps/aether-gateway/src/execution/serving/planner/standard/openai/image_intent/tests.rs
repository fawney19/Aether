use super::*;

#[test]
fn tools_declaration_without_tool_choice_does_not_trigger_image_generation() {
    let body_json = serde_json::json!({
        "model": "gpt-image-2",
        "input": "Draw a mountain observatory",
        "tools": [{"type": "image_generation"}]
    });

    assert!(!openai_request_is_image_generation_intent(
        "gpt-image-2",
        &body_json
    ));
}

#[test]
fn explicit_image_generation_tool_choice_triggers_image_generation() {
    let body_json = serde_json::json!({
        "model": "gpt-image-2",
        "input": "Draw a mountain observatory",
        "tools": [{"type": "image_generation"}],
        "tool_choice": {"type": "image_generation"}
    });

    assert!(openai_request_is_image_generation_intent(
        "gpt-image-2",
        &body_json
    ));
}
