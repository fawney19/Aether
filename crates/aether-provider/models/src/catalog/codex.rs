use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::endpoints::sorted_api_formats;
use super::{normalize_api_format, ModelsFetchPage};

const CODEX_MODELS_MAX_ITEMS: usize = 512;
const CODEX_MODELS_MAX_JSON_BYTES: usize = 8 * 1024 * 1024;

/// Parses the Codex `/models` response without applying the generic cache projection.
///
/// Codex model cards are versioned protocol data. They must remain opaque so future fields and
/// instruction representations survive catalog caching and downstream projection. Invalid entries
/// reject the whole response instead of being skipped and accidentally replacing a complete LKG
/// with a partial directory.
pub(crate) fn parse_codex_models_response_page(body: &Value) -> Result<ModelsFetchPage, String> {
    let serialized = serde_json::to_vec(body)
        .map_err(|_| "Codex models response could not be serialized".to_string())?;
    if serialized.len() > CODEX_MODELS_MAX_JSON_BYTES {
        return Err(format!(
            "Codex models response exceeds {CODEX_MODELS_MAX_JSON_BYTES} bytes"
        ));
    }

    let items = body
        .get("models")
        .and_then(Value::as_array)
        .ok_or_else(|| "Codex models response is missing models array".to_string())?;
    if items.is_empty() {
        return Err("Codex models response contains no models".to_string());
    }
    if items.len() > CODEX_MODELS_MAX_ITEMS {
        return Err(format!(
            "Codex models response exceeds {CODEX_MODELS_MAX_ITEMS} models"
        ));
    }

    let cached_models = merge_codex_models_preserving_cards(items)?;
    let fetched_model_ids = cached_models
        .iter()
        .filter_map(codex_model_identity)
        .map(ToOwned::to_owned)
        .collect();

    Ok(ModelsFetchPage {
        fetched_model_ids,
        cached_models,
        has_more: false,
        next_after_id: None,
    })
}

/// Merges opaque Codex model cards without silently selecting one of two conflicting cards.
///
/// Both `id` and `slug` are mapping identities. Exact duplicate JSON cards can occur when the
/// same catalog is fetched through multiple endpoint transports and are collapsed. If any valid
/// identity is reused by a different card, the response is ambiguous and must not replace a
/// last-known-good catalog.
pub(crate) fn merge_codex_models_preserving_cards(models: &[Value]) -> Result<Vec<Value>, String> {
    let mut merged = Vec::<Value>::with_capacity(models.len());
    let mut index_by_identity = BTreeMap::<String, usize>::new();

    for model in models {
        let identities = codex_model_identities(model)?;
        let mut duplicate_index = None;
        for identity in &identities {
            let Some(existing_index) = index_by_identity.get(*identity).copied() else {
                continue;
            };
            if merged.get(existing_index) != Some(model) {
                return Err(format!(
                    "Codex models response contains conflicting cards for identity '{identity}'"
                ));
            }
            if duplicate_index.is_some_and(|index| index != existing_index) {
                return Err(format!(
                    "Codex models response contains conflicting cards for identity '{identity}'"
                ));
            }
            duplicate_index = Some(existing_index);
        }

        if let Some(existing_index) = duplicate_index {
            for identity in identities {
                index_by_identity
                    .entry(identity.to_string())
                    .or_insert(existing_index);
            }
            continue;
        }

        let model_index = merged.len();
        merged.push(model.clone());
        for identity in identities {
            index_by_identity.insert(identity.to_string(), model_index);
        }
    }

    Ok(merged)
}

fn codex_model_identities(model: &Value) -> Result<Vec<&str>, String> {
    let object = model
        .as_object()
        .ok_or_else(|| "Codex models response contains a non-object model card".to_string())?;
    let mut identities = Vec::with_capacity(2);
    for field in ["id", "slug"] {
        let Some(identity) = object
            .get(field)
            .and_then(Value::as_str)
            .filter(|value| *value == value.trim())
            .filter(|value| valid_codex_model_identity(value))
        else {
            continue;
        };
        if !identities.contains(&identity) {
            identities.push(identity);
        }
    }
    if identities.is_empty() {
        return Err("Codex models response contains a card without a valid id or slug".to_string());
    }
    Ok(identities)
}

pub(crate) fn codex_model_identity(model: &Value) -> Option<&str> {
    let object = model.as_object()?;
    ["slug", "id"].iter().find_map(|field| {
        object
            .get(*field)
            .and_then(Value::as_str)
            .filter(|value| *value == value.trim())
            .filter(|value| valid_codex_model_identity(value))
    })
}

/// Projects opaque Codex cards into the legacy model-cache shape used by permission sync.
///
/// The source cards remain untouched. Only formats from transports that actually returned the
/// card are admitted into `api_formats`; an upstream `api_format` field is protocol data and is
/// preserved as-is rather than interpreted as an Aether endpoint format.
pub fn project_codex_models_for_legacy_cache<'a>(
    successful_transports: impl IntoIterator<Item = (&'a str, &'a [Value])>,
) -> Vec<Value> {
    let mut projected = BTreeMap::<String, serde_json::Map<String, Value>>::new();

    for (endpoint_api_format, models) in successful_transports {
        let api_format = normalize_api_format(endpoint_api_format);
        if api_format.is_empty() {
            continue;
        }

        for model in models {
            let Some(model_id) = codex_model_identity(model).map(ToOwned::to_owned) else {
                continue;
            };
            let Some(source) = model.as_object() else {
                continue;
            };

            let entry = projected.entry(model_id.clone()).or_insert_with(|| {
                let mut card = source.clone();
                card.insert("id".to_string(), Value::String(model_id));
                // `api_formats` is Aether's routing projection. Never inherit a similarly named
                // opaque upstream field when constructing this legacy view.
                card.insert("api_formats".to_string(), Value::Array(Vec::new()));
                card
            });
            let mut formats = entry
                .get("api_formats")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(ToOwned::to_owned)
                        .collect::<BTreeSet<_>>()
                })
                .unwrap_or_default();
            formats.insert(api_format.clone());
            entry.insert(
                "api_formats".to_string(),
                Value::Array(
                    sorted_api_formats(formats)
                        .into_iter()
                        .map(Value::String)
                        .collect(),
                ),
            );
        }
    }

    projected.into_values().map(Value::Object).collect()
}

fn valid_codex_model_identity(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value == value.trim()
        && value
            .chars()
            .all(|character| !character.is_whitespace() && !character.is_control())
}
