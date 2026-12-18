use std::collections::BTreeSet;

use aether_data_contracts::repository::candidates::build_decision_trace;
use aether_data_contracts::DataLayerError;

use super::repositories::GatewayDataState;

pub(crate) use aether_data_contracts::repository::candidates::{
    DecisionTrace, DecisionTraceCandidate,
};

pub(crate) async fn read_decision_trace(
    state: &GatewayDataState,
    request_id: &str,
    attempted_only: bool,
) -> Result<Option<DecisionTrace>, DataLayerError> {
    let Some(trace) = state
        .read_request_candidate_trace(request_id, attempted_only)
        .await?
    else {
        return Ok(None);
    };

    let provider_ids = unique_ids(
        trace
            .candidates
            .iter()
            .filter_map(|item| item.provider_id.as_ref()),
    );
    let endpoint_ids = unique_ids(
        trace
            .candidates
            .iter()
            .filter_map(|item| item.endpoint_id.as_ref()),
    );
    let key_ids = unique_ids(
        trace
            .candidates
            .iter()
            .filter_map(|item| item.key_id.as_ref()),
    );

    let providers = state
        .list_provider_catalog_providers_by_ids(&provider_ids)
        .await?;
    let endpoints = state
        .list_provider_catalog_endpoints_by_ids(&endpoint_ids)
        .await?;
    let keys = state.list_provider_catalog_keys_by_ids(&key_ids).await?;

    Ok(Some(build_decision_trace(
        trace, providers, endpoints, keys,
    )))
}

fn unique_ids<'a>(items: impl Iterator<Item = &'a String>) -> Vec<String> {
    items
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests;
