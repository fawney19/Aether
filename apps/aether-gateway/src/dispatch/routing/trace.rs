use aether_scheduling_routing::{ResolvedRoutingPolicy, RoutingDecisionTrace};

pub(crate) fn build_routing_trace_seed(
    policy: &ResolvedRoutingPolicy,
    client_api_format: &str,
) -> RoutingDecisionTrace {
    RoutingDecisionTrace {
        billing_multiplier: Some(policy.billing_multiplier),
        group_id: policy.group_id.clone(),
        group_name: policy.group_name.clone(),
        group_version: policy.group_version,
        selection_source: policy.selection_source.clone(),
        selected_rules: policy
            .matched_rules
            .iter()
            .map(|rule| rule.id.clone())
            .collect(),
        original_model: policy.requested_model.clone(),
        resolved_model: policy.resolved_model.clone(),
        client_api_format: client_api_format.to_string(),
        client_request_patch_summary: routing_patch_summary(&policy.mutation_plan),
        runtime_facts: aether_scheduling_routing::RoutingRuntimeFacts {
            scheduler_mode: Some(policy.scheduling_mode),
            priority_mode: Some(policy.priority_mode),
            ..Default::default()
        },
        ..RoutingDecisionTrace::default()
    }
}

fn routing_patch_summary(
    plan: &aether_scheduling_routing::MutationPlan,
) -> aether_scheduling_routing::RoutingPatchSummary {
    aether_scheduling_routing::RoutingPatchSummary {
        body_paths: plan
            .body_patch
            .iter()
            .map(|operation| operation.path().to_string())
            .collect(),
        header_names: plan
            .header_patch
            .iter()
            .map(|operation| operation.name().to_string())
            .collect(),
        failed_action: None,
    }
}
