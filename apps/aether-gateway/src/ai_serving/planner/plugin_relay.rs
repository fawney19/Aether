use aether_contracts::{ExecutionPlan, ProviderExecutionTarget};

use crate::ai_serving::{ApiOperation, GatewayProviderTransportSnapshot};
use crate::provider_plugin::{
    planner_url, supported_relay_format, valid_plugin_id, RELAY_ID_HEADER, TOKEN_HEADER,
};
use crate::GatewayError;

const BINDING: &str = "provider_plugin_id";

pub(crate) fn resolve_provider_target(
    format: &str,
    transport: &GatewayProviderTransportSnapshot,
    operation: Option<ApiOperation>,
) -> Result<ProviderExecutionTarget, GatewayError> {
    let Some(value) = transport
        .provider
        .config
        .as_ref()
        .and_then(|config| config.get(BINDING))
    else {
        return Ok(ProviderExecutionTarget::Builtin);
    };
    if value.is_null() {
        return Ok(ProviderExecutionTarget::Builtin);
    }
    let endpoint = crate::ai_serving::normalize_api_format_alias(&transport.endpoint.api_format);
    match transport.provider.provider_type.as_str() {
        "codex"
            if endpoint != "openai:responses"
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
mod tests {
    use super::*;
    use crate::provider_plugin::{executor_url, test_host};
    use serde_json::json;
    use url::Url;

    fn plan(format: &str, stream: bool) -> ExecutionPlan {
        serde_json::from_value(json!({
            "request_id":"r", "provider_id":"p", "endpoint_id":"e", "key_id":"k",
            "method":"POST", "url":"https://provider.example/v1/path?key=private",
            "body":{"json_body":{"contents":[{"parts":[{"text":"hello"}]}]}},
            "headers":{"X-Aether-Plugin-Token":"spoofed", "x-aether-internal-gateway-signature":"internal",
                "x-goog-api-key":"provider-credential", "content-encoding":"gzip"},
            "client_api_format":format,"provider_api_format":format,"stream":stream,
            "model_name":"public-alias", "content_type":"application/json", "content_encoding":"gzip"
        })).unwrap()
    }

    #[tokio::test]
    async fn gemini_relay_preserves_provider_body_and_credentials_and_encodes_the_mapped_model() {
        let host = Url::parse("http://localhost:8089/internal/").unwrap();
        let _host = test_host(&host, "test").await;
        for (stream, action) in [(false, "generateContent"), (true, "streamGenerateContent")] {
            let mut request = plan("gemini:generate_content", stream);
            let original_body = request.body.clone();
            request.target = ProviderExecutionTarget::Plugin {
                plugin_id: "gemini".into(),
            };
            let request = bind_http_plan(request, Some("org/model v2")).unwrap();
            let url = Url::parse(&request.url).unwrap();
            assert_eq!(
                url.path(),
                "/internal/v1/plugins/gemini/proxy/gemini:generate_content"
            );
            let query: std::collections::HashMap<_, _> = url.query_pairs().collect();
            assert_eq!(query["model"], "org/model v2");
            assert_eq!(query["action"], action);
            assert_eq!(
                query.get("alt").map(|v| v.as_ref()),
                stream.then_some("sse")
            );
            assert!(!query.contains_key("key"));
            assert_eq!(request.body, original_body);
            assert_eq!(request.headers["x-goog-api-key"], "provider-credential");
            assert!(!request.headers.contains_key(TOKEN_HEADER));
            assert_eq!(request.headers[RELAY_ID_HEADER], "gemini");
            assert!(!request.headers.contains_key("X-Aether-Plugin-Token"));
            assert!(!request
                .headers
                .contains_key("x-aether-internal-gateway-signature"));
            assert!(request.content_encoding.is_none());
            assert!(!request.headers.contains_key("content-encoding"));
            let remote: ExecutionPlan =
                serde_json::from_slice(&serde_json::to_vec(&request).unwrap()).unwrap();
            assert_eq!(remote, request);
        }
    }

    #[test]
    fn bound_plan_rejects_incompatible_egress_and_an_unbound_plan_never_carries_a_host_token() {
        let mut request = plan("openai:responses", true);
        let direct = bind_http_plan(request.clone(), None).unwrap();
        assert!(!direct.headers.contains_key("X-Aether-Plugin-Token"));
        assert_eq!(direct.url, request.url);
        request.proxy = Some(
            serde_json::from_value(json!({"enabled":true,"node_id":"account-proxy"})).unwrap(),
        );
        request.target = ProviderExecutionTarget::Plugin {
            plugin_id: "codex".into(),
        };
        let err = bind_http_plan(request, None).unwrap_err();
        assert!(matches!(err, GatewayError::Internal(message) if message.contains("egress proxy")));
    }

    #[tokio::test]
    async fn typed_plans_use_local_origin_while_legacy_plans_require_the_planned_origin() {
        let host = Url::parse("http://executor.test:8089/").unwrap();
        let _host = test_host(&host, "test").await;
        for format in [
            "openai:chat",
            "openai:responses",
            "claude:messages",
            "gemini:generate_content",
        ] {
            let mut request = plan(format, true);
            request.method = "post".into();
            request.target = ProviderExecutionTarget::Plugin {
                plugin_id: "sample".into(),
            };
            let mut bound = bind_http_plan(request, Some("org/model v2")).unwrap();
            assert_eq!(bound.method, "POST");
            let local = Url::parse(&bound.url).unwrap();
            assert_eq!(local.path(), format!("/v1/plugins/sample/proxy/{format}"));
            assert_eq!(local.query().is_some(), format == "gemini:generate_content");

            bound.url = bound.url.replace(host.as_str(), "https://planner.test/");
            assert_eq!(executor_url(&bound, "sample").unwrap(), local);

            // A marker-only plan omits the typed target when serialized.
            bound.target = ProviderExecutionTarget::Builtin;
            let mut legacy: ExecutionPlan =
                serde_json::from_value(serde_json::to_value(&bound).unwrap()).unwrap();
            let id = &legacy.headers[RELAY_ID_HEADER];
            assert!(executor_url(&legacy, id).is_err());
            legacy.url = local.to_string();
            assert_eq!(executor_url(&legacy, id).unwrap(), local);
        }
    }

    #[tokio::test]
    async fn planner_and_executor_reject_unsupported_bindings() {
        let host = Url::parse("http://executor.test/").unwrap();
        let _host = test_host(&host, "test").await;
        for (id, format) in [("sample", "unknown"), ("INVALID", "openai:chat")] {
            let mut request = plan(format, false);
            request.target = ProviderExecutionTarget::Plugin {
                plugin_id: id.into(),
            };
            request.url = format!("{host}v1/plugins/{id}/proxy/{format}");
            assert!(executor_url(&request, id).is_err());
            assert!(bind_http_plan(request, None).is_err());
        }
    }
}
