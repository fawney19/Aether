use aether_provider_transport::provider_types::is_codex_cli_backend_url;
use aether_provider_transport::url::{
    build_bigmodel_coding_models_url, build_openai_compatible_models_url,
    openai_compatible_base_includes_unversioned_api_root,
};

use super::{endpoint_supports_rust_models_fetch, normalize_api_format};

pub fn build_models_fetch_url(
    provider_type: &str,
    endpoint_api_format: &str,
    base_url: &str,
) -> Option<(String, String)> {
    build_models_fetch_url_for_client_version(provider_type, endpoint_api_format, base_url, None)
}

pub fn build_models_fetch_url_for_client_version(
    provider_type: &str,
    endpoint_api_format: &str,
    base_url: &str,
    codex_client_version: Option<&str>,
) -> Option<(String, String)> {
    let api_format = normalize_api_format(endpoint_api_format);
    if !endpoint_supports_rust_models_fetch(&api_format) {
        return None;
    }
    let provider_type = provider_type.trim().to_ascii_lowercase();
    let url = if provider_type == "codex" && api_format.starts_with("openai:") {
        build_codex_models_url(base_url, codex_client_version)
    } else if api_format.starts_with("openai:") {
        build_v1_models_url(base_url)
    } else if api_format.starts_with("claude:") {
        build_claude_models_url(base_url)
    } else if api_format.starts_with("gemini:") {
        build_gemini_models_url(base_url)
    } else {
        None
    }?;
    Some((url, api_format))
}

fn build_v1_models_url(base_url: &str) -> Option<String> {
    build_openai_compatible_models_url(base_url)
}

fn build_claude_models_url(base_url: &str) -> Option<String> {
    if let Some(url) = build_deepseek_anthropic_models_url(base_url) {
        return Some(url);
    }

    let (trimmed_base_url, base_query) = split_url_query(base_url);
    let trimmed_base_url = trimmed_base_url.trim_end_matches('/');
    if trimmed_base_url.is_empty() {
        return None;
    }

    let mut url = if trimmed_base_url.ends_with("/models") {
        trimmed_base_url.to_string()
    } else {
        format!("{trimmed_base_url}/models")
    };
    if let Some(query) = base_query.filter(|value| !value.trim().is_empty()) {
        url.push('?');
        url.push_str(query);
    }
    Some(url)
}

pub fn deepseek_anthropic_models_fetch_uses_openai_auth(base_url: &str) -> bool {
    build_deepseek_anthropic_models_url(base_url).is_some()
}

fn build_deepseek_anthropic_models_url(base_url: &str) -> Option<String> {
    let (trimmed_base_url, base_query) = split_url_query(base_url);
    let trimmed_base_url = trimmed_base_url.trim_end_matches('/');
    let normalized = trimmed_base_url.to_ascii_lowercase();
    if normalized != "https://api.deepseek.com/anthropic"
        && normalized != "https://api.deepseek.com/anthropic/v1"
    {
        return None;
    }

    let mut url = "https://api.deepseek.com/models".to_string();
    if let Some(query) = base_query.filter(|value| !value.trim().is_empty()) {
        url.push('?');
        url.push_str(query);
    }
    Some(url)
}

fn build_codex_models_url(base_url: &str, client_version: Option<&str>) -> Option<String> {
    if let Some(url) = build_bigmodel_coding_models_url(base_url) {
        return Some(
            client_version
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|client_version| {
                    replace_or_append_query_param(&url, "client_version", client_version)
                })
                .unwrap_or(url),
        );
    }

    let (trimmed_base_url, query) = split_url_query(base_url);
    let trimmed_base_url = trimmed_base_url.trim_end_matches('/');
    if trimmed_base_url.is_empty() {
        return None;
    }
    let is_codex_backend = is_codex_cli_backend_url(trimmed_base_url)
        || trimmed_base_url.ends_with("/codex")
        || trimmed_base_url.ends_with("/models");
    if !is_codex_backend && openai_compatible_base_includes_unversioned_api_root(base_url) {
        let url = build_openai_compatible_models_url(base_url)?;
        return Some(
            client_version
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|client_version| {
                    replace_or_append_query_param(&url, "client_version", client_version)
                })
                .unwrap_or(url),
        );
    }
    let mut url = if trimmed_base_url.ends_with("/models") {
        trimmed_base_url.to_string()
    } else {
        format!("{trimmed_base_url}/models")
    };
    let explicit_client_version = client_version
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let mut query_parts = query
        .filter(|value| !value.trim().is_empty())
        .map(|value| value.split('&').map(ToOwned::to_owned).collect::<Vec<_>>())
        .unwrap_or_default();
    let has_client_version = query_parts.iter().any(|part| {
        part.split_once('=')
            .map(|(key, _)| key)
            .unwrap_or(part)
            .trim()
            .eq_ignore_ascii_case("client_version")
    });
    if let Some(client_version) = explicit_client_version {
        query_parts.retain(|part| {
            !part
                .split_once('=')
                .map(|(key, _)| key)
                .unwrap_or(part)
                .trim()
                .eq_ignore_ascii_case("client_version")
        });
        query_parts.push(encoded_query_pair("client_version", client_version));
    } else if !has_client_version {
        query_parts.push(format!(
            "client_version={}",
            aether_ai_formats::codex_client_version()
        ));
    }
    if !query_parts.is_empty() {
        url.push('?');
        url.push_str(&query_parts.join("&"));
    }
    Some(url)
}

fn replace_or_append_query_param(url: &str, name: &str, value: &str) -> String {
    let (base, query) = split_url_query(url);
    let mut query_parts = query
        .filter(|query| !query.trim().is_empty())
        .map(|query| query.split('&').map(ToOwned::to_owned).collect::<Vec<_>>())
        .unwrap_or_default();
    query_parts.retain(|part| {
        !part
            .split_once('=')
            .map(|(key, _)| key)
            .unwrap_or(part)
            .trim()
            .eq_ignore_ascii_case(name)
    });
    query_parts.push(encoded_query_pair(name, value));
    format!("{base}?{}", query_parts.join("&"))
}

fn encoded_query_pair(name: &str, value: &str) -> String {
    let name = url::form_urlencoded::byte_serialize(name.as_bytes()).collect::<String>();
    let value = url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>();
    format!("{name}={value}")
}

pub(super) fn build_gemini_models_url(base_url: &str) -> Option<String> {
    let (trimmed_base_url, base_query) = split_url_query(base_url);
    let trimmed_base_url = trimmed_base_url.trim_end_matches('/');
    if trimmed_base_url.is_empty() {
        return None;
    }

    let mut url = if trimmed_base_url.ends_with("/v1beta") {
        format!("{trimmed_base_url}/models")
    } else if trimmed_base_url.contains("/v1beta/models") {
        trimmed_base_url.to_string()
    } else {
        format!("{trimmed_base_url}/v1beta/models")
    };
    if let Some(query) = base_query.filter(|value| !value.trim().is_empty()) {
        url.push('?');
        url.push_str(query);
    }
    Some(url)
}

fn split_url_query(base_url: &str) -> (&str, Option<&str>) {
    let trimmed = base_url.trim();
    trimmed
        .split_once('?')
        .map(|(base, query)| (base, Some(query)))
        .unwrap_or((trimmed, None))
}
