mod candidates;
mod diagnostic;
mod resolve;
mod stream;
mod sync;

use crate::execution::serving::planner::common::resolve_upstream_is_stream_for_provider;
use crate::execution::serving::GatewayProviderTransportSnapshot;

pub(super) use self::candidates::list_local_openai_chat_candidates;
pub(super) use self::diagnostic::set_local_openai_chat_miss_diagnostic;
pub(super) use self::resolve::resolve_local_openai_chat_decision_input;
pub(super) use self::stream::{
    build_local_openai_chat_stream_attempt_source, build_local_openai_chat_stream_plan_and_reports,
};
pub(super) use self::sync::{
    build_local_openai_chat_sync_attempt_source, build_local_openai_chat_sync_plan_and_reports,
};

pub(super) fn openai_chat_upstream_is_stream_for_candidate(
    transport: &GatewayProviderTransportSnapshot,
    provider_api_format: &str,
    client_is_stream: bool,
) -> bool {
    let hard_requires_streaming =
        crate::execution::serving::transport::kiro::is_kiro_claude_messages_transport(
            transport,
            provider_api_format,
        ) || openai_chat_antigravity_requires_upstream_streaming(transport, provider_api_format)
            || openai_chat_gemini_cli_client_stream_requires_upstream_streaming(
                transport,
                provider_api_format,
                client_is_stream,
            );
    resolve_upstream_is_stream_for_provider(
        transport.endpoint.config.as_ref(),
        transport.provider.provider_type.as_str(),
        provider_api_format,
        client_is_stream,
        hard_requires_streaming,
    )
}

fn openai_chat_antigravity_requires_upstream_streaming(
    transport: &GatewayProviderTransportSnapshot,
    provider_api_format: &str,
) -> bool {
    crate::execution::serving::transport::antigravity::is_antigravity_provider_transport(transport)
        && crate::execution::serving::normalize_api_format_alias(provider_api_format)
            == "gemini:generate_content"
}

fn openai_chat_gemini_cli_client_stream_requires_upstream_streaming(
    transport: &GatewayProviderTransportSnapshot,
    provider_api_format: &str,
    client_is_stream: bool,
) -> bool {
    crate::execution::serving::transport::gemini_cli::is_gemini_cli_provider_transport(transport)
        && crate::execution::serving::transport::gemini_cli::gemini_cli_v1internal_requires_upstream_streaming(
            provider_api_format,
            client_is_stream,
        )
}

#[cfg(test)]
mod tests;
