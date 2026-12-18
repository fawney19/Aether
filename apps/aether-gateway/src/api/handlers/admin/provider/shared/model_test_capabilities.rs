use crate::providers::image_capabilities::{
    openai_image_normalize_options_for_provider,
    openai_image_provider_max_generation_count_for_model,
};
use serde_json::{json, Value};

const GROK_IMAGE_MODEL_IDS: &[&str] = &[
    "grok-imagine-image-lite",
    "grok-imagine-image",
    "grok-imagine-image-pro",
    "grok-imagine-image-edit",
];
const GROK_IMAGE_EDIT_MODEL_ID: &str = "grok-imagine-image-edit";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AdminProviderOpenAiImageTestCapability {
    pub(crate) max_generation_count: u64,
}

impl AdminProviderOpenAiImageTestCapability {
    pub(crate) fn supports_generation_count(self, count: u64) -> bool {
        count >= 1 && count <= self.max_generation_count
    }
}

pub(crate) fn admin_provider_openai_image_test_capability(
    provider_type: &str,
    provider_model: Option<&str>,
) -> AdminProviderOpenAiImageTestCapability {
    AdminProviderOpenAiImageTestCapability {
        max_generation_count: openai_image_provider_max_generation_count_for_model(
            provider_type,
            provider_model,
        ),
    }
}

pub(crate) fn admin_provider_openai_image_normalize_options(
    provider_type: &str,
    provider_model: Option<&str>,
) -> crate::execution::serving::OpenAiImageNormalizeOptions {
    openai_image_normalize_options_for_provider(provider_type, provider_model)
}

pub(crate) fn admin_provider_model_test_capabilities_payload(
    provider_type: &str,
    model_id: &str,
    supports_image_generation: bool,
) -> Value {
    let provider_type = provider_type.trim();
    let model_id = model_id.trim();
    let is_grok_image_edit =
        provider_type.eq_ignore_ascii_case("grok") && model_id == GROK_IMAGE_EDIT_MODEL_ID;
    let openai_image = if supports_image_generation {
        Some(json!({
            "max_generation_count": admin_provider_openai_image_test_capability(provider_type, Some(model_id)).max_generation_count,
            "supports_generation": !is_grok_image_edit,
            "supports_edit": is_grok_image_edit,
        }))
    } else {
        None
    };

    json!({
        "openai:image": openai_image,
    })
}

pub(crate) fn admin_provider_model_supports_image_generation(
    provider_type: &str,
    model_id: &str,
    fallback_supports_image_generation: bool,
) -> bool {
    if provider_type.trim().eq_ignore_ascii_case("grok") {
        let model_id = model_id.trim();
        return GROK_IMAGE_MODEL_IDS
            .iter()
            .any(|candidate| model_id.eq_ignore_ascii_case(candidate));
    }
    fallback_supports_image_generation
}

#[cfg(test)]
mod tests;
