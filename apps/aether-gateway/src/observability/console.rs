//! Bounded counters for routes no longer called by a shipped console.
//! Operations tooling still scrapes /_gateway/metrics. Counting the scrape
//! itself would measure the observer, so that endpoint is excluded.
use crate::api::control::GatewayControlDecision;
use aether_runtime_base::{MetricKind, MetricLabel, MetricSample};
use std::collections::BTreeMap;
use std::sync::Mutex;

#[derive(Debug, Default)]
pub(crate) struct ConsoleCompatibilityMetrics(Mutex<BTreeMap<String, u64>>);

// Only return fixed action names from the dispatcher. The three monitoring
// endpoints share dispatch actions with current routes and need an exact match.
pub(crate) fn action(decision: &GatewayControlDecision) -> Option<&str> {
    let kind = decision.route_kind.as_deref()?;
    match (decision.route_family.as_deref()?, kind) {
        ("public_catalog", "global_models")
        | (
            "provider_ops_manage",
            "get_architecture"
            | "execute_provider_action"
            | "get_provider_balance"
            | "refresh_provider_balance"
            | "provider_checkin"
            | "connect_provider"
            | "disconnect_provider"
            | "get_provider_status",
        )
        | (
            "routing_profiles_manage",
            "list_bindings"
            | "create_binding"
            | "update_binding"
            | "delete_binding"
            | "get_group"
            | "dry_run_group"
            | "publish_group"
            | "list_group_versions",
        ) => Some(kind),
        ("monitoring", "user_behavior" | "monitoring_resilience") => {
            match decision.public_path.trim_end_matches('/') {
                "/api/admin/monitoring/system-status" => Some("system_status"),
                "/api/admin/monitoring/resilience-status" => Some("resilience_status"),
                "/api/admin/monitoring/resilience/circuit-history" => Some("circuit_history"),
                _ => None,
            }
        }
        _ => None,
    }
}

impl ConsoleCompatibilityMetrics {
    pub(crate) fn record(&self, decision: &GatewayControlDecision) {
        let Some(name) = action(decision) else { return };
        let mut counters = self.0.lock().unwrap_or_else(|err| err.into_inner());
        if let Some(value) = counters.get_mut(name) {
            *value = value.saturating_add(1);
        } else {
            counters.insert(name.to_owned(), 1);
        }
    }

    pub(crate) fn append_to(&self, samples: &mut Vec<MetricSample>) {
        let counters = self.0.lock().unwrap_or_else(|err| err.into_inner());
        samples.extend(counters.iter().map(|(action, count)| {
            MetricSample::new(
                "console_compatibility_requests_total",
                "Server-only console requests excluding authentication and permission denials",
                MetricKind::Counter,
                *count,
            )
            .with_labels(vec![MetricLabel::new("action", action)])
        }));
    }
}
