use aether_ai_serving::{
    append_ai_execution_contract_fields_to_value, append_ai_ranking_metadata_to_object,
    build_ai_candidate_metadata_from_candidate,
};
use aether_scheduling_selection::{
    SchedulerMinimalCandidateSelectionCandidate, SchedulerRankingOutcome,
};
use serde_json::{Map, Value};

use crate::execution::serving::planner::candidate_resolution::EligibleLocalExecutionCandidate;
use crate::execution::serving::transport::append_transport_diagnostics_to_value;
use crate::execution::serving::GatewayProviderTransportSnapshot;
use crate::execution::serving::{ConversionMode, ExecutionStrategy};

pub(crate) struct LocalExecutionCandidateMetadataParts<'a> {
    pub(crate) eligible: &'a EligibleLocalExecutionCandidate,
    pub(crate) provider_api_format: &'a str,
    pub(crate) client_api_format: &'a str,
    pub(crate) extra_fields: Map<String, Value>,
}

pub(crate) fn append_ranking_metadata_to_object(
    object: &mut Map<String, Value>,
    ranking: &SchedulerRankingOutcome,
) {
    append_ai_ranking_metadata_to_object(object, ranking);
}

pub(crate) fn build_local_execution_candidate_metadata(
    parts: LocalExecutionCandidateMetadataParts<'_>,
) -> Value {
    build_local_execution_candidate_metadata_for_candidate(
        &parts.eligible.candidate,
        Some(parts.eligible.transport.as_ref()),
        parts.provider_api_format,
        parts.client_api_format,
        parts.extra_fields,
    )
}

pub(crate) fn build_local_execution_candidate_metadata_for_candidate(
    candidate: &SchedulerMinimalCandidateSelectionCandidate,
    transport: Option<&GatewayProviderTransportSnapshot>,
    provider_api_format: &str,
    client_api_format: &str,
    extra_fields: Map<String, Value>,
) -> Value {
    append_transport_diagnostics_to_value(
        build_ai_candidate_metadata_from_candidate(
            candidate,
            provider_api_format,
            client_api_format,
            extra_fields,
        ),
        transport,
        client_api_format,
        provider_api_format,
    )
}

pub(crate) fn build_local_execution_candidate_contract_metadata(
    parts: LocalExecutionCandidateMetadataParts<'_>,
    execution_strategy: ExecutionStrategy,
    conversion_mode: ConversionMode,
    provider_contract: &str,
) -> Value {
    append_ai_execution_contract_fields_to_value(
        build_local_execution_candidate_metadata_for_candidate(
            &parts.eligible.candidate,
            Some(parts.eligible.transport.as_ref()),
            parts.provider_api_format,
            parts.client_api_format,
            parts.extra_fields,
        ),
        execution_strategy.as_str(),
        conversion_mode.as_str(),
        parts.client_api_format,
        provider_contract,
    )
}

pub(crate) fn build_local_execution_candidate_contract_metadata_for_candidate(
    candidate: &SchedulerMinimalCandidateSelectionCandidate,
    transport: Option<&GatewayProviderTransportSnapshot>,
    provider_api_format: &str,
    client_api_format: &str,
    extra_fields: Map<String, Value>,
    execution_strategy: ExecutionStrategy,
    conversion_mode: ConversionMode,
    provider_contract: &str,
) -> Value {
    append_ai_execution_contract_fields_to_value(
        build_local_execution_candidate_metadata_for_candidate(
            candidate,
            transport,
            provider_api_format,
            client_api_format,
            extra_fields,
        ),
        execution_strategy.as_str(),
        conversion_mode.as_str(),
        client_api_format,
        provider_contract,
    )
}

#[cfg(test)]
mod tests;
