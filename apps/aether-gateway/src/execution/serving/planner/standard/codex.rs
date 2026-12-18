#[cfg(test)]
mod tests;

pub(crate) use crate::execution::serving::{
    apply_codex_openai_responses_identity_headers, apply_codex_openai_responses_special_body_edits,
    apply_codex_openai_special_headers,
};

pub(crate) fn codex_model_capabilities_for_transport(
    transport: &crate::execution::serving::GatewayProviderTransportSnapshot,
    provider_api_format: &str,
    provider_model: &str,
    source_model: &str,
) -> Option<crate::execution::serving::CodexResponsesModelCapabilities> {
    codex_model_capabilities(
        &transport.provider.provider_type,
        provider_api_format,
        provider_model,
        source_model,
        transport.key.upstream_metadata.as_ref(),
    )
}

fn codex_model_capabilities(
    provider_type: &str,
    provider_api_format: &str,
    provider_model: &str,
    source_model: &str,
    upstream_metadata: Option<&serde_json::Value>,
) -> Option<crate::execution::serving::CodexResponsesModelCapabilities> {
    let uses_codex_model_catalog =
        crate::execution::serving::is_openai_responses_family_format(provider_api_format)
            || crate::execution::serving::api_format_alias_matches(
                provider_api_format,
                "openai:search",
            );
    if !provider_type.trim().eq_ignore_ascii_case("codex") || !uses_codex_model_catalog {
        return None;
    }
    Some(
        crate::execution::serving::resolve_codex_responses_model_capabilities(
            provider_model,
            source_model,
            upstream_metadata,
        ),
    )
}
