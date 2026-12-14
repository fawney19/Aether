//! Wire contract shared by the HTTP planner and the executor.
use aether_contracts::ExecutionPlan;
use url::Url;

use super::{host_base_url, valid_plugin_id};
use crate::GatewayError;

const GEMINI: &str = "gemini:generate_content";

pub(crate) fn supported_relay_format(format: &str) -> bool {
    matches!(
        format,
        "openai:chat" | "openai:responses" | "claude:messages" | GEMINI
    )
}

fn relay_url(id: &str, format: &str) -> Result<Url, GatewayError> {
    if !valid_plugin_id(id) || !supported_relay_format(format) {
        return Err(GatewayError::Internal(
            "invalid provider plugin binding".into(),
        ));
    }
    let mut host = host_base_url()?;
    host.path_segments_mut()
        .map_err(|_| GatewayError::Internal("invalid provider plugin host".into()))?
        .pop_if_empty()
        .extend(["v1", "plugins", id, "proxy", format]);
    Ok(host)
}

pub(crate) fn planner_url(
    plan: &ExecutionPlan,
    id: &str,
    mapped_model: Option<&str>,
) -> Result<Url, GatewayError> {
    let mut host = relay_url(id, &plan.provider_api_format)?;
    if plan.provider_api_format == GEMINI {
        let model = mapped_model
            .or(plan.model_name.as_deref())
            .filter(|model| !model.is_empty())
            .ok_or_else(|| {
                GatewayError::Internal("Gemini provider plugin requires a mapped model".into())
            })?;
        let mut query = host.query_pairs_mut();
        query.append_pair("model", model);
        query.append_pair(
            "action",
            if plan.stream {
                "streamGenerateContent"
            } else {
                "generateContent"
            },
        );
        if plan.stream {
            query.append_pair("alt", "sse");
        }
    }
    Ok(host)
}

/// Typed plans may originate in another network. Plans carrying only the legacy
/// marker still require an exact match with the executor's own host URL.
pub(crate) fn executor_url(plan: &ExecutionPlan, id: &str) -> Result<Url, GatewayError> {
    let invalid = || GatewayError::Internal("Invalid provider plugin relay destination".into());
    if plan.proxy.is_some() || plan.transport_profile.is_some() || plan.method != "POST" {
        return Err(invalid());
    }
    let mut destination = relay_url(id, &plan.provider_api_format)?;
    let planned = Url::parse(&plan.url).map_err(|_| invalid())?;
    if planned.path() != destination.path() || planned.fragment().is_some() {
        return Err(invalid());
    }
    if plan.provider_api_format == GEMINI {
        destination.set_query(planned.query());
    } else if planned.query().is_some() {
        return Err(invalid());
    }
    if plan.target.is_builtin() && planned != destination {
        return Err(invalid());
    }
    Ok(destination)
}
