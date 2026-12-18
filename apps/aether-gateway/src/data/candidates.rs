use aether_data_contracts::DataLayerError;

use super::repositories::GatewayDataState;

pub(crate) use aether_data_contracts::repository::candidates::{
    RequestCandidateFinalStatus, RequestCandidateTrace,
};

pub(crate) async fn read_request_candidate_trace(
    state: &GatewayDataState,
    request_id: &str,
    attempted_only: bool,
) -> Result<Option<RequestCandidateTrace>, DataLayerError> {
    let all_candidates = if attempted_only {
        state
            .list_attempted_request_candidates_by_request_id(request_id)
            .await?
    } else {
        state
            .list_request_candidates_by_request_id(request_id)
            .await?
    };
    Ok(RequestCandidateTrace::from_candidates(
        request_id,
        all_candidates,
        attempted_only,
    ))
}

#[cfg(test)]
mod tests;
