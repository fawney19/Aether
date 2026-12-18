mod create;
mod endpoint;
mod template;
mod update;

fn validate_plugin_binding(
    provider_type: &str,
    config: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    if let Some(id) = config.get(aether_provider_catalog::plugin::BINDING_FIELD) {
        if !aether_provider_catalog::plugin::supports_provider_type(provider_type) {
            return Err("反代插件仅支持 custom 或 codex 类型".into());
        }
        if !id
            .as_str()
            .is_some_and(aether_provider_catalog::plugin::valid_plugin_id)
        {
            return Err("无效的反代插件 ID".into());
        }
    }
    Ok(())
}

fn normalize_provider_request_timeout(value: Option<f64>) -> Result<Option<f64>, String> {
    let max = aether_contracts::MAX_EXECUTION_REQUEST_TIMEOUT_SECS as f64;
    match value {
        Some(value) if (1.0..=max).contains(&value) => Ok(Some(value)),
        Some(_) => Err(format!(
            "request_timeout 必须是 1 到 {} 之间的数字",
            aether_contracts::MAX_EXECUTION_REQUEST_TIMEOUT_SECS
        )),
        None => Ok(None),
    }
}

fn normalize_provider_stream_first_byte_timeout(value: Option<f64>) -> Result<Option<f64>, String> {
    let max = aether_contracts::MAX_EXECUTION_STREAM_FIRST_BYTE_TIMEOUT_SECS as f64;
    match value {
        Some(value) if (1.0..=max).contains(&value) => Ok(Some(value)),
        Some(_) => Err(format!(
            "stream_first_byte_timeout 必须是 1 到 {} 之间的数字",
            aether_contracts::MAX_EXECUTION_STREAM_FIRST_BYTE_TIMEOUT_SECS
        )),
        None => Ok(None),
    }
}

pub(crate) use self::create::build_admin_create_provider_record;
pub(crate) use self::endpoint::build_admin_fixed_provider_endpoint_record;
pub(crate) use self::template::{
    apply_admin_fixed_provider_endpoint_template_overrides,
    reconcile_admin_fixed_provider_template_endpoints,
    reconcile_admin_fixed_provider_template_endpoints_after_update,
};
pub(crate) use self::update::build_admin_update_provider_record;

#[cfg(test)]
mod tests;
