use aether_scheduling_selection::SchedulerMinimalCandidateSelectionCandidate;

use super::super::{GatewayError, LocalOpenAiChatDecisionInput};
use crate::execution::serving::planner::candidate_resolution::SkippedLocalExecutionCandidate;
use crate::execution::serving::planner::candidate_source::{
    preselect_local_execution_candidates_with_serving, LocalCandidatePreselectionKeyMode,
};
use crate::execution::serving::PlannerAppState;
use crate::AppState;

pub(crate) async fn list_local_openai_chat_candidates(
    state: &AppState,
    input: &LocalOpenAiChatDecisionInput,
    require_streaming: bool,
) -> Result<
    (
        Vec<SchedulerMinimalCandidateSelectionCandidate>,
        Vec<SkippedLocalExecutionCandidate>,
    ),
    GatewayError,
> {
    let outcome = preselect_local_execution_candidates_with_serving(
        PlannerAppState::new(state),
        &input.model_directive_policy,
        "openai:chat",
        &input.requested_model,
        None,
        require_streaming,
        input.required_capabilities.as_ref(),
        &input.auth_snapshot,
        input.routing_policy.as_ref(),
        input.client_session_affinity.as_ref(),
        false,
        LocalCandidatePreselectionKeyMode::ProviderEndpointKeyModel,
    )
    .await?;

    Ok((outcome.candidates, outcome.skipped_candidates))
}
