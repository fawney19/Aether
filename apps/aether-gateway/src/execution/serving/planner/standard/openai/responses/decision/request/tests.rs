use super::*;

#[test]
fn openai_responses_image_bridge_builds_images_api_body() {
    let body_json = json!({
        "model": "gpt-image-2",
        "input": "Draw a glass city",
        "tools": [
            {
                "type": "image_generation",
                "size": "1024x1024",
                "output_format": "png"
            }
        ],
        "tool_choice": {
            "type": "image_generation"
        }
    });

    let (provider_body, summary) = build_openai_image_provider_body_from_openai_responses_body(
        &body_json,
        "gpt-image-2",
        true,
    )
    .expect("responses image body should convert");

    assert_eq!(provider_body["model"], "gpt-image-2");
    assert_eq!(provider_body["prompt"], "Draw a glass city");
    assert_eq!(provider_body["size"], "1024x1024");
    assert_eq!(provider_body["output_format"], "png");
    assert_eq!(provider_body["stream"], true);
    assert!(provider_body.get("tools").is_none());
    assert!(provider_body.get("input").is_none());
    assert_eq!(summary["operation"], "generate");
    assert_eq!(summary["output_format"], "png");

    let (sync_provider_body, _) = build_openai_image_provider_body_from_openai_responses_body(
        &body_json,
        "gpt-image-2",
        false,
    )
    .expect("responses image body should convert for a sync upstream");
    assert!(sync_provider_body.get("stream").is_none());
}

#[test]
fn responses_image_bridge_uses_the_shared_mapped_model_projection() {
    let body_json = json!({
        "model": "image-alias",
        "input": "Draw a glass city",
        "tools": [{
            "type": "image_generation",
            "quality": "high",
            "n": 2
        }],
        "tool_choice": {"type": "image_generation"}
    });
    let (body, _) =
        build_openai_image_provider_body_from_openai_responses_body(&body_json, "dall-e-3", false)
            .expect("Responses image body should convert before provider projection");

    assert!(project_openai_image_api_request_body(
        &body,
        "dall-e-3",
        OpenAiImageOperation::Generate,
        1,
    )
    .is_none());
    let single = json!({
        "model": "dall-e-3",
        "prompt": "Draw a glass city",
        "quality": "high",
        "n": 1
    });
    let projected = project_openai_image_api_request_body(
        &single,
        "dall-e-3",
        OpenAiImageOperation::Generate,
        1,
    )
    .expect("DALL-E 3 single image request should project");
    assert_eq!(projected["quality"], "hd");

    let codex_overflow = json!({
        "model": "gpt-image-2",
        "prompt": "Draw a glass city",
        "n": 11
    });
    assert!(project_codex_openai_image_api_request_body(
        &codex_overflow,
        OpenAiImageOperation::Generate
    )
    .is_none());
}

#[test]
fn chatgpt_web_responses_image_body_preserves_usage_options() {
    let body_json = json!({
        "model": "gpt-image-2",
        "input": "Draw a glass city",
        "tools": [
            {
                "type": "image_generation",
                "size": "1024x1024",
                "quality": "high",
                "output_format": "png",
                "partial_images": 2
            }
        ],
        "tool_choice": {
            "type": "image_generation"
        }
    });

    let (provider_body, summary) =
        build_chatgpt_web_image_provider_body_from_openai_responses_body(&body_json, "gpt-image-2")
            .expect("responses image body should convert");

    assert_eq!(provider_body["quality"], "high");
    assert_eq!(provider_body["partial_images"], 2);
    assert_eq!(summary["quality"], "high");
    assert_eq!(summary["partial_images"], 2);
}
