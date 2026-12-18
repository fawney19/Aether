//! Provider model catalogs. The strategy chooses a transport and this module
//! interprets its responses, selects endpoints and prepares cache entries.

use serde_json::Value;

mod cache;
mod codex;
mod endpoints;
mod metadata;
mod presets;
mod response;
mod urls;

#[cfg(test)]
mod tests;

pub use cache::{aggregate_models_for_cache, apply_model_filters};
pub use codex::project_codex_models_for_legacy_cache;
pub(crate) use codex::{
    codex_model_identity, merge_codex_models_preserving_cards, parse_codex_models_response_page,
};
pub use endpoints::{
    endpoint_supports_rust_models_fetch, json_string_list, select_models_fetch_endpoint,
    selected_models_fetch_endpoints,
};
pub use metadata::{
    merge_upstream_metadata, model_catalog_upstream_metadata, upstream_metadata_namespace_updates,
};
pub use presets::{preset_models_for_provider, provider_type_uses_preset_models};
pub use response::{
    extract_error_message, parse_models_response, parse_models_response_page,
    parse_windsurf_model_configs_response,
};
pub use urls::{
    build_models_fetch_url, build_models_fetch_url_for_client_version,
    deepseek_anthropic_models_fetch_uses_openai_auth,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFetchRunSummary {
    pub attempted: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelsFetchSuccess {
    pub fetched_model_ids: Vec<String>,
    pub cached_models: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelsFetchPage {
    pub fetched_model_ids: Vec<String>,
    pub cached_models: Vec<Value>,
    pub has_more: bool,
    pub next_after_id: Option<String>,
}

fn normalize_api_format(value: &str) -> String {
    aether_ai_formats::normalize_api_format_alias(value)
}
