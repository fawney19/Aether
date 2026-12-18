use crate::execution::serving::transport::{
    build_same_format_provider_upstream_url as build_same_format_provider_upstream_url_impl,
    SameFormatProviderUpstreamUrlParams,
};
use crate::execution::serving::GatewayProviderTransportSnapshot;

use super::super::LocalSameFormatProviderSpec;

pub(crate) fn build_same_format_upstream_url(
    parts: &http::request::Parts,
    transport: &GatewayProviderTransportSnapshot,
    mapped_model: &str,
    provider_api_format: &str,
    spec: LocalSameFormatProviderSpec,
    upstream_is_stream: bool,
    kiro_auth: Option<&crate::execution::serving::transport::kiro::KiroRequestAuth>,
    provider_request_body: Option<&serde_json::Value>,
) -> Option<String> {
    build_same_format_provider_upstream_url_impl(
        transport,
        SameFormatProviderUpstreamUrlParams {
            provider_api_format,
            mapped_model,
            upstream_is_stream,
            request_query: parts.uri.query(),
            kiro_api_region: kiro_auth.map(|auth| auth.auth_config.effective_api_region()),
            api_operation: spec.operation,
            provider_request_body,
        },
    )
}
