pub(crate) fn normalized_signature(api_format: &str) -> Option<&'static str> {
    match crate::execution::serving::normalize_api_format_alias(api_format).as_str() {
        "gemini:generate_content" => Some("gemini:generate_content"),
        "gemini:interactions" => Some("gemini:interactions"),
        "gemini:embedding" => Some("gemini:embedding"),
        "gemini:video" => Some("gemini:video"),
        "gemini:files" => Some("gemini:files"),
        _ => None,
    }
}

pub(crate) fn local_path(api_format: &str) -> Option<&'static str> {
    match crate::execution::serving::normalize_api_format_alias(api_format).as_str() {
        "gemini" | "gemini:generate_content" => Some("/v1beta/models/{model}:{action}"),
        "gemini:interactions" => Some("/v1/interactions"),
        "gemini:embedding" => Some("/v1beta/models/{model}:{action}"),
        "gemini:video" => Some("/v1beta/models/{model}:predictLongRunning"),
        "gemini:files" => Some("/v1beta/files"),
        _ => None,
    }
}
