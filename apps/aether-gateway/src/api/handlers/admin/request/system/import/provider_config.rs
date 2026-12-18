//! Provider configuration, endpoint formats, proxy references and legacy secret placeholders.
use super::super::{AdminAppState, ADMIN_SYSTEM_EXPORT_CREDENTIALS_NOT_EXPORTED};
use super::user_fields::validate_imported_decimal_storage;
use crate::api::ai::admin_endpoint_signature_parts;
use crate::api::handlers::admin::shared::{normalize_json_object, normalize_string_list};
use crate::api::handlers::shared::{
    canonicalize_provider_ops_base_url, provider_ops_credential_binding_from_config,
    seal_provider_ops_credential, PROVIDER_OPS_PERSISTENT_SECRET_FIELDS,
    PROVIDER_OPS_TRANSIENT_METADATA_FIELDS, PROVIDER_OPS_TRANSIENT_SECRET_FIELDS,
};
use aether_admin::provider::models_write as admin_provider_models_write_pure;
use aether_admin::provider::redaction::{
    admin_restore_secret_safe_body_rules, admin_restore_secret_safe_header_rules,
    admin_restore_secret_safe_json, admin_restore_secret_safe_proxy,
};
use aether_admin::system::AdminSystemConfigProviderKey as ImportedProviderKey;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn trim_required(value: &str, field_name: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{field_name} 不能为空"));
    }
    Ok(trimmed.to_string())
}

pub(super) fn normalize_optional_price(
    value: Option<f64>,
    field_name: &str,
) -> Result<Option<f64>, String> {
    let value = admin_provider_models_write_pure::normalize_optional_price(value, field_name)?;
    if let Some(value) = value {
        validate_imported_decimal_storage(value, field_name)?;
    }
    Ok(value)
}

pub(super) fn normalize_supported_capabilities(value: Option<Vec<String>>) -> Option<Value> {
    normalize_string_list(value).map(|items| json!(items))
}

pub(super) fn normalize_import_auth_config(value: Option<Value>) -> Result<Option<Value>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    match value {
        Value::Null => Ok(None),
        Value::String(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            let parsed = serde_json::from_str::<Value>(trimmed)
                .map_err(|_| "auth_config 必须是 JSON 对象或 JSON 字符串".to_string())?;
            normalize_json_object(Some(parsed), "auth_config")
        }
        other => normalize_json_object(Some(other), "auth_config"),
    }
}

pub(super) fn is_imported_redacted_secret(value: &str) -> bool {
    matches!(value.trim(), "***" | "********")
}

fn imported_value_contains_redacted_secret(value: &Value) -> bool {
    match value {
        Value::String(value) => is_imported_redacted_secret(value),
        Value::Array(items) => items.iter().any(imported_value_contains_redacted_secret),
        Value::Object(object) => object.values().any(imported_value_contains_redacted_secret),
        _ => false,
    }
}

pub(super) fn imported_config_credentials_not_exported(
    root: &Map<String, Value>,
) -> Result<bool, String> {
    let Some(value) = root.get("credential_state") else {
        return Ok(false);
    };
    match value {
        Value::String(value) if value.trim() == ADMIN_SYSTEM_EXPORT_CREDENTIALS_NOT_EXPORTED => {
            Ok(true)
        }
        _ => Err("配置导出 credential_state 无效".to_string()),
    }
}

fn contains_rule_redaction_marker(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().any(contains_rule_redaction_marker),
        Value::Object(object) => {
            object.iter().any(|(key, value)| {
                matches!(
                    key.as_str(),
                    "has_value" | "has_pattern" | "has_replacement"
                ) && value.as_bool() == Some(true)
            }) || object.values().any(contains_rule_redaction_marker)
        }
        _ => false,
    }
}

fn strip_imported_redaction_placeholders(value: Value) -> Option<Value> {
    match value {
        Value::String(value) if is_imported_redacted_secret(&value) => None,
        Value::Array(items) => Some(Value::Array(
            items
                .into_iter()
                .filter(|item| !contains_rule_redaction_marker(item))
                .filter_map(strip_imported_redaction_placeholders)
                .collect(),
        )),
        Value::Object(object) => Some(Value::Object(
            object
                .into_iter()
                .filter(|(key, _)| {
                    !matches!(
                        key.as_str(),
                        "has_credentials" | "has_value" | "has_pattern" | "has_replacement"
                    )
                })
                .filter_map(|(key, value)| {
                    strip_imported_redaction_placeholders(value).map(|value| (key, value))
                })
                .collect(),
        )),
        value => Some(value),
    }
}

pub(super) fn prepare_imported_secret_safe_json(
    existing: Option<&Value>,
    incoming: Option<Value>,
    credentials_not_exported: bool,
) -> Option<Value> {
    let incoming = incoming?;
    if !credentials_not_exported {
        return Some(incoming);
    }
    if let Some(existing) = existing {
        return strip_imported_redaction_placeholders(admin_restore_secret_safe_json(
            Some(existing),
            &incoming,
        ));
    }
    strip_imported_redaction_placeholders(incoming)
}

fn prepare_imported_secret_safe_rules(
    existing: Option<&Value>,
    incoming: Option<Value>,
    credentials_not_exported: bool,
    restore: fn(Option<&Value>, &Value) -> Value,
) -> Option<Value> {
    let incoming = incoming?;
    if !credentials_not_exported {
        return Some(incoming);
    }

    let restored = existing
        .map(|existing| restore(Some(existing), &incoming))
        .unwrap_or_else(|| incoming.clone());
    let (Some(incoming_rules), Some(restored_rules)) = (incoming.as_array(), restored.as_array())
    else {
        return strip_imported_redaction_placeholders(restored);
    };

    Some(Value::Array(
        incoming_rules
            .iter()
            .zip(restored_rules)
            .filter_map(|(incoming_rule, restored_rule)| {
                let contains_placeholder = contains_rule_redaction_marker(incoming_rule)
                    || imported_value_contains_redacted_secret(incoming_rule);
                if contains_placeholder
                    && (existing.is_none()
                        || imported_value_contains_redacted_secret(restored_rule))
                {
                    return None;
                }
                strip_imported_redaction_placeholders(restored_rule.clone())
            })
            .collect(),
    ))
}

pub(super) fn prepare_imported_secret_safe_header_rules(
    existing: Option<&Value>,
    incoming: Option<Value>,
    credentials_not_exported: bool,
) -> Option<Value> {
    prepare_imported_secret_safe_rules(
        existing,
        incoming,
        credentials_not_exported,
        admin_restore_secret_safe_header_rules,
    )
}

pub(super) fn prepare_imported_secret_safe_body_rules(
    existing: Option<&Value>,
    incoming: Option<Value>,
    credentials_not_exported: bool,
) -> Option<Value> {
    prepare_imported_secret_safe_rules(
        existing,
        incoming,
        credentials_not_exported,
        admin_restore_secret_safe_body_rules,
    )
}

pub(super) fn prepare_imported_secret_safe_proxy(
    existing: Option<&Value>,
    incoming: Option<Value>,
    credentials_not_exported: bool,
    node_id_map: &BTreeMap<String, String>,
) -> Option<Value> {
    let incoming = remap_import_proxy(incoming, node_id_map)?;
    let incoming = if credentials_not_exported {
        if existing.is_some() {
            admin_restore_secret_safe_proxy(existing, &incoming)
        } else {
            strip_imported_redaction_placeholders(incoming)?
        }
    } else {
        incoming
    };
    Some(incoming)
}

pub(super) fn prepare_imported_provider_config(
    state: &AdminAppState<'_>,
    provider_id: &str,
    fallback_base_url: Option<&str>,
    existing: Option<&Value>,
    incoming: Option<Value>,
    credentials_not_exported: bool,
) -> Result<Option<Value>, String> {
    if credentials_not_exported {
        return normalize_json_object(
            prepare_imported_secret_safe_json(existing, incoming, true),
            "config",
        );
    }
    encrypt_imported_provider_config(state, provider_id, fallback_base_url, incoming)
}

pub(super) fn imported_provider_ops_fallback_base_url(
    raw_provider: &Map<String, Value>,
) -> Option<String> {
    raw_provider
        .get("endpoints")
        .and_then(Value::as_array)
        .and_then(|endpoints| endpoints.first())
        .and_then(Value::as_object)
        .and_then(|endpoint| endpoint.get("base_url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            raw_provider
                .get("website")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned)
        })
}

fn imported_provider_key_credentials_not_exported(item: &ImportedProviderKey) -> bool {
    item.credential_state.as_deref().map(str::trim)
        == Some(ADMIN_SYSTEM_EXPORT_CREDENTIALS_NOT_EXPORTED)
}

pub(super) fn validate_imported_provider_key_credential_state(
    item: &ImportedProviderKey,
) -> Result<bool, String> {
    let credentials_not_exported = imported_provider_key_credentials_not_exported(item);
    if item.credential_state.is_some() && !credentials_not_exported {
        return Err("Provider Key credential_state 无效".to_string());
    }
    if credentials_not_exported
        && (item
            .api_key
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
            || item.auth_config.is_some())
    {
        return Err("credential_state=not_exported 的 Provider Key 不允许包含凭据字段".to_string());
    }
    if item
        .api_key
        .as_deref()
        .is_some_and(is_imported_redacted_secret)
        || item
            .auth_config
            .as_ref()
            .is_some_and(imported_value_contains_redacted_secret)
    {
        return Err("Provider Key 脱敏占位符不能作为凭据导入".to_string());
    }
    Ok(credentials_not_exported)
}

fn encrypt_imported_provider_config(
    state: &AdminAppState<'_>,
    provider_id: &str,
    fallback_base_url: Option<&str>,
    config: Option<Value>,
) -> Result<Option<Value>, String> {
    let Some(mut config) = normalize_json_object(config, "config")? else {
        return Ok(None);
    };
    let Some(provider_ops) = config
        .get_mut("provider_ops")
        .and_then(Value::as_object_mut)
    else {
        return Ok(Some(config));
    };
    let raw_base_url = provider_ops
        .get("base_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or(fallback_base_url)
        .ok_or_else(|| "RecoveryBackup Provider Ops 缺少 base_url".to_string())?;
    let destination =
        canonicalize_provider_ops_base_url(raw_base_url).map_err(ToString::to_string)?;
    provider_ops.insert(
        "base_url".to_string(),
        Value::String(destination.base_url().to_string()),
    );
    let binding = provider_ops_credential_binding_from_config(
        provider_id,
        provider_ops,
        destination.base_url(),
    )
    .map_err(ToString::to_string)?;
    let Some(credentials) = provider_ops
        .get_mut("connector")
        .and_then(Value::as_object_mut)
        .and_then(|connector| connector.get_mut("credentials"))
        .and_then(Value::as_object_mut)
    else {
        return Ok(Some(config));
    };

    for field in PROVIDER_OPS_TRANSIENT_SECRET_FIELDS
        .iter()
        .chain(PROVIDER_OPS_TRANSIENT_METADATA_FIELDS)
    {
        credentials.remove(*field);
    }
    for field in PROVIDER_OPS_PERSISTENT_SECRET_FIELDS {
        let Some(Value::String(raw)) = credentials.get_mut(*field) else {
            continue;
        };
        if raw.is_empty() {
            continue;
        }
        if is_imported_redacted_secret(raw) {
            return Err("Provider Ops 脱敏占位符不能作为凭据导入".to_string());
        }
        if raw.starts_with("aether-") {
            return Err(
                "RecoveryBackup Provider Ops 凭据必须是明文，不能包含密文 envelope".to_string(),
            );
        }
        let encrypted = seal_provider_ops_credential(state.app(), &binding, field, raw)
            .map_err(ToString::to_string)?;
        *raw = encrypted;
    }

    Ok(Some(config))
}

fn remap_import_proxy(
    proxy: Option<Value>,
    node_id_map: &BTreeMap<String, String>,
) -> Option<Value> {
    let proxy = match proxy {
        Some(Value::Object(map)) if map.is_empty() => return None,
        Some(Value::Object(map)) => map,
        _ => return None,
    };
    let Some(Value::String(old_node_id)) = proxy.get("node_id") else {
        return Some(Value::Object(proxy));
    };
    let old_node_id = old_node_id.trim();
    if old_node_id.is_empty() {
        return Some(Value::Object(proxy));
    }
    let new_node_id = node_id_map.get(old_node_id)?;
    let mut remapped = proxy;
    remapped.insert("node_id".to_string(), json!(new_node_id));
    Some(Value::Object(remapped))
}

pub(super) fn normalize_import_endpoint_format(value: &str) -> Result<String, String> {
    let normalized = match value.trim().to_ascii_lowercase().as_str() {
        "openai:cli" => "openai:responses",
        "openai:compact" => "openai:responses:compact",
        "openai_image" | "images" | "image" | "/v1/images/generations" | "/v1/images/edits" => {
            "openai:image"
        }
        "claude:chat" | "claude:cli" => "claude:messages",
        "gemini:chat" | "gemini:cli" => "gemini:generate_content",
        _ => value.trim(),
    };
    admin_endpoint_signature_parts(normalized)
        .map(|(signature, _, _)| signature.to_string())
        .ok_or_else(|| format!("无效的 api_format: {value}"))
}

pub(super) fn fixed_provider_import_endpoint_supported(
    provider_type: &str,
    api_format: &str,
) -> bool {
    crate::provider_transport::provider_types::fixed_provider_template(provider_type).is_none()
        || crate::provider_transport::provider_types::fixed_provider_endpoint_template_by_api_format(
            provider_type,
            api_format,
        )
        .is_some()
}

pub(super) fn normalize_import_key_formats(
    item: &ImportedProviderKey,
    provider_endpoint_formats: &BTreeSet<String>,
) -> (Vec<String>, Vec<String>) {
    let source = item
        .api_formats
        .clone()
        .filter(|items| !items.is_empty())
        .or_else(|| {
            item.supported_endpoints
                .clone()
                .filter(|items| !items.is_empty())
        })
        .unwrap_or_else(|| provider_endpoint_formats.iter().cloned().collect());

    let mut normalized = Vec::new();
    let mut missing = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in source {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(api_format) = normalize_import_endpoint_format(trimmed) else {
            missing.push(trimmed.to_string());
            continue;
        };
        if !seen.insert(api_format.clone()) {
            continue;
        }
        if !provider_endpoint_formats.is_empty() && !provider_endpoint_formats.contains(&api_format)
        {
            missing.push(api_format);
            continue;
        }
        normalized.push(api_format);
    }

    (normalized, missing)
}
