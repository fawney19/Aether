pub(crate) fn normalized_signature(api_format: &str) -> Option<&'static str> {
    match crate::execution::serving::normalize_api_format_alias(api_format).as_str() {
        "doubao:embedding" => Some("doubao:embedding"),
        _ => None,
    }
}

pub(crate) fn local_path(api_format: &str) -> Option<&'static str> {
    match crate::execution::serving::normalize_api_format_alias(api_format).as_str() {
        "doubao:embedding" => Some("/v1/embeddings"),
        _ => None,
    }
}
