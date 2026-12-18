use super::*;

#[test]
fn image_count_capabilities_follow_provider_and_model_contracts() {
    assert_eq!(openai_image_gateway_max_generation_count(), 10);
    assert_eq!(openai_image_provider_max_generation_count("grok"), 4);
    assert_eq!(openai_image_provider_max_generation_count("openai"), 10);
    assert_eq!(openai_image_provider_max_generation_count("codex"), 10);
    assert_eq!(openai_image_provider_max_generation_count("xai"), 10);
    assert_eq!(openai_image_provider_max_generation_count("custom"), 1);
    assert_eq!(
        openai_image_provider_max_generation_count_for_model("openai", Some("dall-e-3")),
        1
    );
    assert_eq!(
        openai_image_normalize_options_for_provider("openai", Some("dall-e-3")),
        OpenAiImageNormalizeOptions::with_max_generation_count(1)
    );
}
