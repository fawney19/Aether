use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;

use crate::execution::serving::planner::candidate_preparation::{
    prepare_header_authenticated_candidate, resolve_candidate_mapped_model, OauthPreparationContext,
};
use crate::execution::serving::planner::spec_metadata::local_video_create_spec_metadata;
use crate::execution::serving::transport::xai::video::{
    convert_openai_video_request, is_explicit_native_video_path, is_native_video_request,
};
use crate::execution::serving::transport::{
    build_video_create_headers, build_video_create_request_body, build_video_create_upstream_url,
    resolve_video_create_auth, video_create_transport_unsupported_reason,
    ProviderVideoCreateFamily, ProviderVideoCreateHeadersInput,
};
use crate::execution::serving::{
    apply_xai_upstream_payload_edits, CandidateFailureDiagnostic, GatewayProviderTransportSnapshot,
    PlannerAppState,
};
use crate::{AppState, GatewayError};

use super::support::{
    mark_skipped_local_video_candidate, mark_skipped_local_video_candidate_with_failure_diagnostic,
    LocalVideoCreateCandidateAttempt, LocalVideoCreateDecisionInput,
};
use super::{LocalVideoCreateFamily, LocalVideoCreateSpec};

pub(super) struct LocalVideoCreateCandidatePayloadParts {
    pub(super) transport: Arc<GatewayProviderTransportSnapshot>,
    pub(super) auth_header: String,
    pub(super) auth_value: String,
    pub(super) mapped_model: String,
    pub(super) provider_request_headers: BTreeMap<String, String>,
    pub(super) provider_request_body: Value,
    pub(super) upstream_url: String,
}

pub(super) async fn resolve_local_video_create_candidate_payload_parts(
    state: &AppState,
    parts: &http::request::Parts,
    body_json: &serde_json::Value,
    trace_id: &str,
    input: &LocalVideoCreateDecisionInput,
    attempt: &LocalVideoCreateCandidateAttempt,
    spec: LocalVideoCreateSpec,
) -> Result<Option<LocalVideoCreateCandidatePayloadParts>, GatewayError> {
    let spec_metadata = local_video_create_spec_metadata(spec);
    let candidate = &attempt.eligible.candidate;
    let transport = &attempt.eligible.transport;
    let effective_headers = input.effective_headers(&parts.headers);
    if is_explicit_native_video_path(parts.uri.path())
        && !transport.provider.provider_type.eq_ignore_ascii_case("xai")
    {
        return Ok(None);
    }

    let provider_family = provider_video_create_family(spec.family);
    let transport_unsupported_reason = video_create_transport_unsupported_reason(
        transport,
        provider_family,
        spec_metadata.api_format,
    );
    if let Some(skip_reason) = transport_unsupported_reason {
        mark_skipped_local_video_candidate(
            state,
            input,
            trace_id,
            candidate,
            attempt.candidate_index,
            &attempt.candidate_id,
            skip_reason,
        )
        .await;
        return Ok(None);
    }

    let prepared_candidate = match prepare_header_authenticated_candidate(
        PlannerAppState::new(state),
        transport,
        candidate,
        resolve_video_create_auth(transport, provider_family),
        OauthPreparationContext {
            trace_id,
            api_format: spec_metadata.api_format,
            operation: "video_create_candidate_request",
        },
    )
    .await
    {
        Ok(prepared) => prepared,
        Err(skip_reason) => {
            mark_skipped_local_video_candidate(
                state,
                input,
                trace_id,
                candidate,
                attempt.candidate_index,
                &attempt.candidate_id,
                skip_reason,
            )
            .await;
            return Ok(None);
        }
    };
    let auth_header = prepared_candidate.auth_header;
    let auth_value = prepared_candidate.auth_value;

    let mapped_model = match resolve_candidate_mapped_model(candidate) {
        Ok(mapped_model) => mapped_model,
        Err(skip_reason) => {
            mark_skipped_local_video_candidate(
                state,
                input,
                trace_id,
                candidate,
                attempt.candidate_index,
                &attempt.candidate_id,
                skip_reason,
            )
            .await;
            return Ok(None);
        }
    };

    let Some(upstream_url) = build_video_create_upstream_url(
        transport,
        parts.uri.path(),
        parts.uri.query(),
        &mapped_model,
        provider_family,
    ) else {
        mark_skipped_local_video_candidate_with_failure_diagnostic(
            state,
            input,
            trace_id,
            candidate,
            attempt.candidate_index,
            &attempt.candidate_id,
            "upstream_url_missing",
            CandidateFailureDiagnostic::upstream_url_missing(
                spec_metadata.api_format,
                spec_metadata.api_format,
                "video_upstream_url",
            ),
        )
        .await;
        return Ok(None);
    };

    let Some(mut provider_request_body) = build_video_create_request_body(
        body_json,
        provider_family,
        &mapped_model,
        transport.endpoint.body_rules.as_ref(),
        Some(effective_headers),
    ) else {
        mark_skipped_local_video_candidate_with_failure_diagnostic(
            state,
            input,
            trace_id,
            candidate,
            attempt.candidate_index,
            &attempt.candidate_id,
            "transport_body_rules_apply_failed",
            CandidateFailureDiagnostic::body_rules_apply_failed(
                spec_metadata.api_format,
                spec_metadata.api_format,
                "video_body_rules",
            ),
        )
        .await;
        return Ok(None);
    };
    if transport.provider.provider_type.eq_ignore_ascii_case("xai")
        && !is_native_video_request(&transport.provider.provider_type, parts.uri.path())
    {
        provider_request_body =
            convert_openai_video_request(&provider_request_body).map_err(|message| {
                GatewayError::Client {
                    status: http::StatusCode::BAD_REQUEST,
                    message: message.to_string(),
                }
            })?;
    }
    apply_xai_upstream_payload_edits(
        &mut provider_request_body,
        transport.provider.provider_type.as_str(),
        spec_metadata.api_format,
    );

    let Some(provider_request_headers) =
        build_video_create_headers(ProviderVideoCreateHeadersInput {
            transport,
            headers: effective_headers,
            auth_header: &auth_header,
            auth_value: &auth_value,
            header_rules: transport.endpoint.header_rules.as_ref(),
            provider_request_body: &provider_request_body,
            original_request_body: body_json,
        })
    else {
        mark_skipped_local_video_candidate_with_failure_diagnostic(
            state,
            input,
            trace_id,
            candidate,
            attempt.candidate_index,
            &attempt.candidate_id,
            "transport_header_rules_apply_failed",
            CandidateFailureDiagnostic::header_rules_apply_failed(
                spec_metadata.api_format,
                spec_metadata.api_format,
                "video_header_rules",
            ),
        )
        .await;
        return Ok(None);
    };

    Ok(Some(LocalVideoCreateCandidatePayloadParts {
        transport: Arc::clone(transport),
        auth_header,
        auth_value,
        mapped_model,
        provider_request_headers,
        provider_request_body,
        upstream_url,
    }))
}

fn provider_video_create_family(family: LocalVideoCreateFamily) -> ProviderVideoCreateFamily {
    match family {
        LocalVideoCreateFamily::OpenAi => ProviderVideoCreateFamily::OpenAi,
        LocalVideoCreateFamily::Gemini => ProviderVideoCreateFamily::Gemini,
    }
}
