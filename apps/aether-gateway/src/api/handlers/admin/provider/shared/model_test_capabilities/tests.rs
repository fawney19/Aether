use super::*;

#[test]
fn grok_image_generation_models_expose_multi_image_capability() {
    let payload =
        admin_provider_model_test_capabilities_payload("grok", "grok-imagine-image", true);

    assert_eq!(payload["openai:image"]["max_generation_count"], 4);
    assert_eq!(payload["openai:image"]["supports_generation"], true);
    assert_eq!(payload["openai:image"]["supports_edit"], false);
}

#[test]
fn grok_image_edit_model_is_edit_only_for_generation_tests() {
    let payload =
        admin_provider_model_test_capabilities_payload("grok", "grok-imagine-image-edit", true);

    assert_eq!(payload["openai:image"]["max_generation_count"], 4);
    assert_eq!(payload["openai:image"]["supports_generation"], false);
    assert_eq!(payload["openai:image"]["supports_edit"], true);
}

#[test]
fn non_image_models_report_null_image_test_capability() {
    let payload = admin_provider_model_test_capabilities_payload("openai", "gpt-5.5", false);

    assert!(payload["openai:image"].is_null());
}

#[test]
fn dall_e_3_reports_its_model_specific_generation_limit() {
    let payload = admin_provider_model_test_capabilities_payload("openai", "dall-e-3", true);

    assert_eq!(payload["openai:image"]["max_generation_count"], 1);
}

#[test]
fn grok_image_support_uses_catalog_model_ids_not_global_fallback() {
    assert!(admin_provider_model_supports_image_generation(
        "grok",
        "grok-imagine-image-pro",
        false,
    ));
    assert!(!admin_provider_model_supports_image_generation(
        "grok",
        "grok-4.20-fast",
        true,
    ));
}
