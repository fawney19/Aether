use aether_contracts::{ExecutionPlan, ProviderExecutionTarget};

use crate::execution::serving::{ApiOperation, GatewayProviderTransportSnapshot};
use crate::providers::plugins::{planner_url, RELAY_ID_HEADER, TOKEN_HEADER};
use crate::GatewayError;

use aether_provider_catalog::plugin::{
    supported_relay_format, uses_plugin_endpoint, valid_plugin_id, BINDING_FIELD,
};

pub(crate) fn resolve_provider_target(
    format: &str,
    transport: &GatewayProviderTransportSnapshot,
    operation: Option<ApiOperation>,
) -> Result<ProviderExecutionTarget, GatewayError> {
    let Some(value) = transport
        .provider
        .config
        .as_ref()
        .and_then(|config| config.get(BINDING_FIELD))
    else {
        return Ok(ProviderExecutionTarget::Builtin);
    };
    if value.is_null() {
        return Ok(ProviderExecutionTarget::Builtin);
    }
    let endpoint =
        crate::execution::serving::normalize_api_format_alias(&transport.endpoint.api_format);
    match transport.provider.provider_type.as_str() {
        "codex"
            if !uses_plugin_endpoint("codex", &endpoint)
                || format != "openai:responses"
                || matches!(
                    operation,
                    Some(
                        ApiOperation::OpenAiResponsesCompact
                            | ApiOperation::OpenAiMemoriesSummarize
                    )
                ) =>
        {
            return Ok(ProviderExecutionTarget::Builtin)
        }
        "codex" | "custom" => {}
        _ => {
            return Err(GatewayError::Internal(
                "provider plugin binding requires a custom or Codex provider".into(),
            ))
        }
    }
    if !supported_relay_format(format)
        || matches!(
            operation,
            Some(
                ApiOperation::ClaudeCountTokens
                    | ApiOperation::OpenAiResponsesCompact
                    | ApiOperation::OpenAiMemoriesSummarize
            )
        )
    {
        return Err(GatewayError::Internal(
            "provider plugin does not support this API operation".into(),
        ));
    }
    let id = value
        .as_str()
        .filter(|id| valid_plugin_id(id))
        .ok_or_else(|| GatewayError::Internal("invalid provider plugin ID".into()))?;
    Ok(ProviderExecutionTarget::Plugin {
        plugin_id: id.to_owned(),
    })
}

/// The single finalization point for HTTP plans from serving and admin tests.
pub(crate) fn bind_http_plan(
    mut plan: ExecutionPlan,
    mapped_model: Option<&str>,
) -> Result<ExecutionPlan, GatewayError> {
    let Some(id) = plan.target.plugin_id() else {
        plan.headers.retain(|name, _| {
            !name.eq_ignore_ascii_case(TOKEN_HEADER) && !name.eq_ignore_ascii_case(RELAY_ID_HEADER)
        });
        return Ok(plan);
    };
    if !plan.method.eq_ignore_ascii_case("POST") || plan.body.json_body.is_none() {
        return Err(GatewayError::Internal(
            "provider plugin relay requires a JSON POST request".into(),
        ));
    }
    if plan
        .proxy
        .as_ref()
        .is_some_and(|proxy| proxy.enabled != Some(false))
        || plan.transport_profile.is_some()
    {
        return Err(GatewayError::Internal("provider plugin relay does not support the configured egress proxy or transport profile".into()));
    }
    plan.url = planner_url(&plan, id, mapped_model)?.into();
    // The executor accepts only the canonical HTTP verb.
    plan.method.make_ascii_uppercase();
    plan.proxy = None;
    plan.content_encoding = None;
    plan.headers.retain(|name, _| {
        let name = name.to_ascii_lowercase();
        !name.starts_with("x-aether-")
            && !name.starts_with("x-forwarded-")
            && !matches!(
                name.as_str(),
                "proxy-authorization"
                    | "proxy-connection"
                    | "host"
                    | "content-length"
                    | "content-encoding"
                    | "transfer-encoding"
                    | "forwarded"
                    | "cookie"
                    | "connection"
                    | "upgrade"
            )
    });
    // Older executors still read the marker. Current executors use the typed target.
    plan.headers.insert(RELAY_ID_HEADER.into(), id.into());
    plan.headers
        .entry("content-type".into())
        .or_insert_with(|| "application/json".into());
    Ok(plan)
}

#[cfg(test)]
mod tests;
