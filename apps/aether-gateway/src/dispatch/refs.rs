use aether_scheduling_dispatch::{
    DispatchCandidateRef, DispatchRankFacts, KeyRef, PoolRef, ProviderEndpointRef,
};

use crate::execution::serving::{EligibleLocalExecutionCandidate, LocalExecutionCandidateKind};

pub(crate) fn dispatch_ref_for_local_candidate(
    eligible: &EligibleLocalExecutionCandidate,
) -> DispatchCandidateRef {
    let rank = DispatchRankFacts {
        provider_priority: eligible.candidate.provider_priority,
        key_priority: Some(eligible.candidate.key_internal_priority),
        ranking_reason: eligible.ranking.as_ref().and_then(|ranking| {
            ranking
                .promoted_by
                .or(ranking.demoted_by)
                .map(str::to_string)
        }),
    };

    match eligible.kind {
        LocalExecutionCandidateKind::SingleKey => DispatchCandidateRef::SingleKey {
            key: key_ref_for_candidate(eligible),
            rank,
        },
        LocalExecutionCandidateKind::PoolGroup => DispatchCandidateRef::PoolRef {
            pool: pool_ref_for_candidate(eligible),
            rank,
        },
    }
}

pub(crate) fn key_ref_for_candidate(eligible: &EligibleLocalExecutionCandidate) -> KeyRef {
    KeyRef {
        provider_id: eligible.candidate.provider_id.clone(),
        endpoint_id: eligible.candidate.endpoint_id.clone(),
        key_id: eligible.candidate.key_id.clone(),
        model_id: eligible.candidate.model_id.clone(),
        selected_provider_model_name: eligible.candidate.selected_provider_model_name.clone(),
        api_format: eligible.candidate.endpoint_api_format.clone(),
    }
}

pub(crate) fn pool_ref_for_candidate(eligible: &EligibleLocalExecutionCandidate) -> PoolRef {
    PoolRef {
        provider_id: eligible.candidate.provider_id.clone(),
        endpoint_id: eligible.candidate.endpoint_id.clone(),
        model_id: eligible.candidate.model_id.clone(),
        selected_provider_model_name: eligible.candidate.selected_provider_model_name.clone(),
        api_format: eligible.candidate.endpoint_api_format.clone(),
        pool_group_id: eligible
            .orchestration
            .candidate_group_id
            .clone()
            .unwrap_or_else(|| pool_group_id_for_provider_endpoint(eligible)),
    }
}

pub(crate) fn provider_endpoint_ref_for_candidate(
    eligible: &EligibleLocalExecutionCandidate,
) -> ProviderEndpointRef {
    ProviderEndpointRef {
        provider_id: eligible.candidate.provider_id.clone(),
        endpoint_id: eligible.candidate.endpoint_id.clone(),
        model_id: eligible.candidate.model_id.clone(),
        selected_provider_model_name: eligible.candidate.selected_provider_model_name.clone(),
        api_format: eligible.candidate.endpoint_api_format.clone(),
    }
}

fn pool_group_id_for_provider_endpoint(eligible: &EligibleLocalExecutionCandidate) -> String {
    format!(
        "provider={}|endpoint={}|model={}|selected_model={}|api_format={}",
        eligible.candidate.provider_id,
        eligible.candidate.endpoint_id,
        eligible.candidate.model_id,
        eligible.candidate.selected_provider_model_name,
        eligible.candidate.endpoint_api_format
    )
}

#[cfg(test)]
mod tests;
