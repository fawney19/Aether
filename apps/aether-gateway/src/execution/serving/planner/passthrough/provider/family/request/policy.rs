use crate::execution::serving::planner::spec_metadata::LocalExecutionSurfaceSpecMetadata;
use crate::execution::serving::transport::{
    classify_same_format_provider_request_behavior_for_operation as classify_same_format_provider_request_behavior_impl,
    resolve_same_format_provider_direct_auth as resolve_same_format_provider_direct_auth_impl,
    same_format_provider_transport_supported as same_format_provider_transport_supported_impl,
    same_format_provider_transport_unsupported_reason as same_format_provider_transport_unsupported_reason_impl,
    should_try_same_format_provider_oauth_auth as should_try_same_format_provider_oauth_auth_impl,
    GatewayProviderTransportSnapshot, SameFormatProviderFamily, SameFormatProviderRequestBehavior,
    SameFormatProviderRequestBehaviorParams,
};

use super::super::LocalSameFormatProviderFamily;

pub(super) fn classify_same_format_provider_request_behavior(
    transport: &GatewayProviderTransportSnapshot,
    provider_api_format: &str,
    spec_metadata: LocalExecutionSurfaceSpecMetadata,
    api_operation: Option<crate::execution::serving::ApiOperation>,
) -> SameFormatProviderRequestBehavior {
    classify_same_format_provider_request_behavior_impl(
        transport,
        SameFormatProviderRequestBehaviorParams {
            require_streaming: spec_metadata.require_streaming,
            provider_api_format,
            report_kind: spec_metadata
                .report_kind
                .expect("same-format provider specs should declare report kind"),
        },
        api_operation,
    )
}

pub(super) fn same_format_provider_transport_supported(
    behavior: &SameFormatProviderRequestBehavior,
    transport: &GatewayProviderTransportSnapshot,
    family: LocalSameFormatProviderFamily,
    api_format: &str,
) -> bool {
    same_format_provider_transport_supported_impl(
        behavior,
        transport,
        same_format_provider_family(family),
        api_format,
    )
}

pub(super) fn same_format_provider_transport_unsupported_reason(
    behavior: &SameFormatProviderRequestBehavior,
    transport: &GatewayProviderTransportSnapshot,
    family: LocalSameFormatProviderFamily,
    api_format: &str,
) -> Option<&'static str> {
    same_format_provider_transport_unsupported_reason_impl(
        behavior,
        transport,
        same_format_provider_family(family),
        api_format,
    )
}

pub(super) fn should_try_same_format_provider_oauth_auth(
    behavior: &SameFormatProviderRequestBehavior,
    transport: &GatewayProviderTransportSnapshot,
    family: LocalSameFormatProviderFamily,
    provider_api_format: &str,
) -> bool {
    should_try_same_format_provider_oauth_auth_impl(
        behavior,
        transport,
        same_format_provider_family(family),
        provider_api_format,
    )
}

pub(super) fn resolve_same_format_provider_direct_auth(
    behavior: &SameFormatProviderRequestBehavior,
    transport: &GatewayProviderTransportSnapshot,
    family: LocalSameFormatProviderFamily,
    provider_api_format: &str,
) -> Option<(String, String)> {
    resolve_same_format_provider_direct_auth_impl(
        behavior,
        transport,
        same_format_provider_family(family),
        provider_api_format,
    )
}

fn same_format_provider_family(family: LocalSameFormatProviderFamily) -> SameFormatProviderFamily {
    match family {
        LocalSameFormatProviderFamily::Standard => SameFormatProviderFamily::Standard,
        LocalSameFormatProviderFamily::Gemini => SameFormatProviderFamily::Gemini,
    }
}
