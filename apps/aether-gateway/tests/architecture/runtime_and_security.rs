use std::path::Path;

use super::*;

fn production_workspace_source(path: &Path) -> String {
    let source = std::fs::read_to_string(path).expect("source file should be readable");
    // Gateway test modules are separate files. A test-only import near the top
    // must not hide the remainder of the production module from these checks.
    if path.starts_with(Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
        || path.starts_with(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/aether-gateway/src"),
        )
    {
        return source;
    }
    source
        .split("#[cfg(test)]")
        .next()
        .unwrap_or(&source)
        .to_string()
}

#[test]
fn gateway_production_body_collection_stays_bounded() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_rust_files(&root, &mut files);
    let forbidden = [
        "to_bytes(body, usize::MAX)",
        "to_bytes(request.into_body(), usize::MAX)",
        "to_bytes(response.into_body(), usize::MAX)",
        "into_body(),\n        usize::MAX",
    ];
    let violations = files
        .into_iter()
        .filter(|path| !is_test_path(path))
        .filter_map(|path| {
            let source = production_workspace_source(&path);
            let hits = forbidden
                .iter()
                .filter(|pattern| source.contains(**pattern))
                .copied()
                .collect::<Vec<_>>();
            if hits.is_empty() {
                None
            } else {
                Some(format!("{} -> {}", path.display(), hits.join(", ")))
            }
        })
        .collect::<Vec<_>>();

    assert!(
        violations.is_empty(),
        "production body collection must use explicit limits:\n{}",
        violations.join("\n")
    );
}

#[test]
fn tunnel_node_status_delivery_stays_bounded() {
    let source =
        read_workspace_file("apps/aether-gateway/src/infrastructure/tunnel/embedded/hub.rs");
    assert!(
        !source.contains("unbounded_channel::<NodeStatusEvent>"),
        "tunnel node status delivery must not use an unbounded channel"
    );
    assert!(
        source.contains("bounded_queue::<NodeStatusEvent>"),
        "tunnel node status delivery must use the tracked bounded queue"
    );
}

#[test]
fn gateway_small_runtime_shims_stay_deleted() {
    for path in [
        "apps/aether-gateway/src/hooks/audit.rs",
        "apps/aether-gateway/src/hooks/shadow.rs",
        "apps/aether-gateway/src/auth/runtime.rs",
        "apps/aether-gateway/src/auth/trusted.rs",
        "apps/aether-gateway/src/usage/runtime.rs",
        "apps/aether-gateway/src/usage/config.rs",
        "apps/aether-gateway/src/usage/queue.rs",
        "apps/aether-gateway/src/usage/event.rs",
        "apps/aether-gateway/src/execution/executor/diagnostics.rs",
        "apps/aether-gateway/src/execution/executor/reports.rs",
        "apps/aether-gateway/src/execution/executor/retries.rs",
        "apps/aether-gateway/src/query/billing/mod.rs",
        "apps/aether-gateway/src/query/monitoring/mod.rs",
        "apps/aether-gateway/src/state/runtime/security/mod.rs",
        "apps/aether-gateway/src/state/runtime/payments/mod.rs",
    ] {
        assert!(
            !workspace_file_exists(path),
            "{path} should stay removed after M6 shim cleanup"
        );
    }

    for legacy in ["hooks/mod.rs", "auth/mod.rs", "control/auth/mod.rs"] {
        assert!(
            !workspace_file_exists(&format!("apps/aether-gateway/src/{legacy}")),
            "{legacy} should stay removed"
        );
    }
    let ops = read_workspace_file("apps/aether-gateway/src/api/ops.rs");
    assert!(
        ops.contains(
            "use crate::usage::http::{get_request_audit_bundle, get_request_usage_audit};"
        ),
        "operational routes should access request audits directly through usage/http"
    );

    let auth_mod = read_workspace_file("apps/aether-gateway/src/identity/mod.rs");
    for pattern in [
        "resolve_execution_runtime_auth_context",
        "should_buffer_request_for_local_auth",
        "GatewayControlAuthContext",
        "request_model_local_rejection",
        "trusted_auth_local_rejection",
        "GatewayLocalAuthRejection",
    ] {
        assert!(
            auth_mod.contains(pattern),
            "identity/mod.rs should expose {pattern}"
        );
    }
    for forbidden in ["mod runtime;", "mod trusted;"] {
        assert!(
            !auth_mod.contains(forbidden),
            "identity/mod.rs should not keep local shim {forbidden}"
        );
    }

    let usage_mod = read_workspace_file("apps/aether-gateway/src/usage/mod.rs");
    assert!(
        usage_mod.contains("pub(crate) use aether_usage_runtime::UsageRuntime;"),
        "usage/mod.rs should expose UsageRuntime directly from aether_usage_runtime"
    );
    assert!(
        !usage_mod.contains("mod runtime;"),
        "usage/mod.rs should not keep a local runtime shim"
    );
    for forbidden in ["mod config;", "mod queue;", "mod event;"] {
        assert!(
            !usage_mod.contains(forbidden),
            "usage/mod.rs should not keep deleted shim module {forbidden}"
        );
    }

    let executor_mod = read_workspace_file("apps/aether-gateway/src/execution/executor/mod.rs");
    for forbidden in ["mod diagnostics;", "mod reports;", "mod retries;"] {
        assert!(
            !executor_mod.contains(forbidden),
            "executor/mod.rs should not keep deleted shim module {forbidden}"
        );
    }
}

#[test]
fn runtime_state_owns_redis_runtime_boundaries() {
    let forbidden_business_patterns = [
        "use redis::",
        "redis::cmd",
        "::redis::cmd",
        "::redis::Script",
        "aether_data_runtime::driver::redis",
        "RedisKvRunner",
        "RedisLockRunner",
        "RedisStreamRunner",
        "redis_kv_runner(",
    ];
    let mut violations = Vec::new();
    for root in [
        "apps/aether-gateway/src",
        "apps/aether-tunnel/src",
        "crates/aether-admin/src",
        "crates/aether-billing/src",
        "crates/aether-provider/models/src",
        "crates/aether-provider/pool/src",
        "crates/aether-runtime/base/src",
        "crates/aether-task/runtime/src",
        "crates/aether-usage/runtime/src",
        "crates/aether-provider/transport/src",
        "crates/aether-wallet/src",
    ] {
        for path in collect_workspace_rust_files(root) {
            if is_test_path(&path) {
                continue;
            }
            let source = production_workspace_source(&path);
            let hits = forbidden_business_patterns
                .iter()
                .filter(|pattern| source.contains(**pattern))
                .copied()
                .collect::<Vec<_>>();
            if !hits.is_empty() {
                violations.push(format!("{} -> {}", path.display(), hits.join(", ")));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "business/runtime crates must use aether-runtime-state instead of Redis directly:\n{}",
        violations.join("\n")
    );

    let mut dependency_violations = Vec::new();
    for manifest in [
        "apps/aether-gateway/Cargo.toml",
        "apps/aether-tunnel/Cargo.toml",
        "crates/aether-admin/Cargo.toml",
        "crates/aether-billing/Cargo.toml",
        "crates/aether-provider/models/Cargo.toml",
        "crates/aether-provider/pool/Cargo.toml",
        "crates/aether-provider/transport/Cargo.toml",
        "crates/aether-runtime/base/Cargo.toml",
        "crates/aether-task/runtime/Cargo.toml",
        "crates/aether-usage/runtime/Cargo.toml",
        "crates/aether-wallet/Cargo.toml",
    ] {
        let cargo = read_workspace_file(manifest);
        for forbidden in ["redis.workspace", "redis ="] {
            if cargo.contains(forbidden) {
                dependency_violations.push(format!("{manifest} -> {forbidden}"));
            }
        }
    }
    assert!(
        dependency_violations.is_empty(),
        "business/runtime crates must not depend on redis directly:\n{}",
        dependency_violations.join("\n")
    );

    // Only the private, test-gated module owns the isolated Redis fixture.
    let runtime_root = "crates/aether-runtime/state/src";
    let entry = read_workspace_file(&format!("{runtime_root}/lib.rs"));
    assert!(entry.contains("#[cfg(test)]\nmod tests;"));
    let tests = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(runtime_root)
        .join("tests");
    let runtime_sources = collect_workspace_rust_files(runtime_root)
        .into_iter()
        .filter(|path| !path.starts_with(&tests))
        .collect::<Vec<_>>();
    let mut runtime_state_violations = Vec::new();
    for path in &runtime_sources {
        if path
            .components()
            .any(|component| component.as_os_str() == "redis")
        {
            continue;
        }
        let source = production_workspace_source(path);
        let hits = [
            "use redis::",
            "redis::cmd",
            "::redis::cmd",
            "::redis::Script",
        ]
        .iter()
        .filter(|pattern| source.contains(**pattern))
        .copied()
        .collect::<Vec<_>>();
        if !hits.is_empty() {
            runtime_state_violations.push(format!("{} -> {}", path.display(), hits.join(", ")));
        }
    }
    assert!(
        runtime_state_violations.is_empty(),
        "only crates/aether-runtime/state/src/redis may depend on the redis crate directly:\n{}",
        runtime_state_violations.join("\n")
    );

    let mut runtime_connection_violations = Vec::new();
    for path in &runtime_sources {
        if path.ends_with("crates/aether-runtime/state/src/redis/client.rs") {
            continue;
        }
        let source = production_workspace_source(path);
        if source.contains("get_multiplexed_async_connection") {
            runtime_connection_violations.push(path.display().to_string());
        }
    }
    assert!(
        runtime_connection_violations.is_empty(),
        "runtime Redis connections must be initialized only by redis/client.rs:\n{}",
        runtime_connection_violations.join("\n")
    );
}

#[test]
fn aether_data_stays_free_of_redis_runtime_backends() {
    let cargo = read_workspace_file("crates/aether-data/runtime/Cargo.toml");
    assert!(
        !cargo.contains("redis.workspace"),
        "aether-data-runtime should not depend on redis; runtime Redis belongs to aether-runtime-state"
    );

    for removed_path in [
        "crates/aether-data/runtime/src/backend/redis.rs",
        "crates/aether-data/runtime/src/backend/locks.rs",
        "crates/aether-data/runtime/src/backend/workers.rs",
        "crates/aether-data/runtime/src/driver/redis/mod.rs",
    ] {
        assert!(
            !workspace_file_exists(removed_path),
            "{removed_path} should stay removed from aether-data-runtime"
        );
    }

    for path in collect_workspace_rust_files("crates/aether-data/runtime/src") {
        let source = production_workspace_source(&path);
        for forbidden in [
            "pub mod redis",
            "driver::redis",
            "RedisBackend",
            "DataLockBackends",
            "DataWorkerBackends",
            "redis::cmd",
            "use redis::",
        ] {
            assert!(
                !source.contains(forbidden),
                "{} should not keep Redis runtime backend surface {forbidden}",
                path.display()
            );
        }
    }
}

#[test]
fn gateway_request_candidate_trace_type_is_owned_by_aether_data_contracts() {
    let gateway_candidates = read_workspace_file("apps/aether-gateway/src/data/candidates.rs");
    assert!(
        gateway_candidates.contains("aether_data_contracts::repository::candidates"),
        "data/candidates.rs should depend on aether-data-contracts request candidate types"
    );
    assert!(
        gateway_candidates.contains("RequestCandidateTrace::from_candidates"),
        "data/candidates.rs should build traces through shared candidate trace helper"
    );
    for pattern in [
        "pub(crate) enum RequestCandidateFinalStatus",
        "pub(crate) struct RequestCandidateTrace",
        "fn derive_final_status(",
    ] {
        assert!(
            !gateway_candidates.contains(pattern),
            "data/candidates.rs should not own local request candidate trace logic {pattern}"
        );
    }

    let candidate_types =
        read_workspace_file("crates/aether-scheduling/contracts/src/candidates/types.rs");
    for pattern in [
        "pub enum RequestCandidateFinalStatus",
        "pub struct RequestCandidateTrace",
        "pub fn derive_request_candidate_final_status(",
        "pub fn from_candidates(",
    ] {
        assert!(
            candidate_types.contains(pattern),
            "aether-scheduling-contracts candidate types should own {pattern}"
        );
    }
}

#[test]
fn gateway_decision_trace_type_is_owned_by_aether_data_contracts() {
    let gateway_decision_trace =
        read_workspace_file("apps/aether-gateway/src/data/decision_trace.rs");
    assert!(
        gateway_decision_trace.contains("aether_data_contracts::repository::candidates"),
        "data/decision_trace.rs should depend on aether-data-contracts candidate trace types"
    );
    assert!(
        gateway_decision_trace.contains("build_decision_trace"),
        "data/decision_trace.rs should build enriched traces through shared decision trace helper"
    );
    for pattern in [
        "pub(crate) struct DecisionTraceCandidate",
        "pub(crate) struct DecisionTrace",
        "fn enrich_candidate(",
    ] {
        assert!(
            !gateway_decision_trace.contains(pattern),
            "data/decision_trace.rs should not own local decision trace logic {pattern}"
        );
    }

    let candidate_types =
        read_workspace_file("crates/aether-scheduling/contracts/src/candidates/types.rs");
    for pattern in [
        "pub struct DecisionTraceCandidate",
        "pub struct DecisionTrace",
        "pub fn build_decision_trace(",
    ] {
        assert!(
            candidate_types.contains(pattern),
            "aether-scheduling-contracts candidate types should own {pattern}"
        );
    }
}

#[test]
fn scheduler_candidate_runtime_paths_depend_on_scheduler_core_and_state_trait() {
    let scheduler_mod = read_workspace_file("apps/aether-gateway/src/dispatch/scheduler/mod.rs");
    let candidate_mod =
        read_workspace_file("apps/aether-gateway/src/dispatch/scheduler/candidate/mod.rs");
    assert!(
        !scheduler_mod.contains("mod health;"),
        "scheduler/mod.rs should not keep the legacy health re-export module"
    );
    for pattern in [
        "count_recent_rpm_requests_for_provider_key",
        "count_recent_rpm_requests_for_provider_key_since",
        "is_provider_key_circuit_open",
        "provider_key_health_score",
        "provider_key_rpm_allows_request_since",
        "PROVIDER_KEY_RPM_WINDOW_SECS",
        "SchedulerMinimalCandidateSelectionCandidate",
        "read_ranked_minimal_candidate_selection",
        "read_cached_scheduler_affinity_target",
        "list_selectable_candidates",
        "list_selectable_candidates_for_required_capability_without_requested_model",
        "MinimalCandidateSelectionRowSource",
        "SchedulerRuntimeState",
    ] {
        assert!(
            !scheduler_mod.contains(pattern),
            "scheduler/mod.rs should not re-export scheduler helper {pattern}"
        );
    }
    assert!(
        candidate_mod.contains("SchedulerMinimalCandidateSelectionCandidate"),
        "candidate/mod.rs should depend on scheduler minimal candidate DTO"
    );
    assert!(
        !candidate_mod.contains("build_ranked_minimal_candidate_selection"),
        "candidate/mod.rs should not own the scheduler ranked minimal candidate builder anymore"
    );
    assert!(
        !candidate_mod.contains("collect_global_model_names_for_required_capability"),
        "candidate/mod.rs should not own the scheduler capability model-name collector anymore"
    );
    assert!(
        !candidate_mod.contains("collect_selectable_candidates_from_keys"),
        "candidate/mod.rs should not own the scheduler selectable-candidate collector anymore"
    );
    assert!(
        !candidate_mod.contains("auth_api_key_concurrency_limit_reached("),
        "candidate/mod.rs should not own the scheduler auth api key concurrency helper anymore"
    );
    assert!(
        !candidate_mod.contains("pub(crate) struct SchedulerMinimalCandidateSelectionCandidate"),
        "candidate/mod.rs should not own the minimal candidate DTO"
    );
    for pattern in [
        "pub(crate) async fn read_ranked_minimal_candidate_selection(",
        "pub(crate) async fn select_minimal_candidate(",
        "pub(crate) fn read_cached_scheduler_affinity_target(",
        "async fn collect_selectable_candidates(",
    ] {
        assert!(
            !candidate_mod.contains(pattern),
            "candidate/mod.rs should not expose test-only scheduler helper {pattern}"
        );
    }
    for pattern in [
        "pub(crate) async fn list_selectable_candidates(",
        "pub(crate) async fn list_selectable_candidates_for_required_capability_without_requested_model(",
    ] {
        assert!(
            candidate_mod.contains(pattern),
            "candidate/mod.rs should host scheduler selection entrypoint {pattern}"
        );
    }
    for pattern in [
        "resolve_provider_model_name(&row",
        "extract_global_priority_for_format(",
        "compare_affinity_order(",
        "row_supports_required_capability(&row",
        "selected.push(candidate);",
        "if let Some(target) = cached_affinity_target",
        "count_recent_active_requests_for_api_key(",
    ] {
        assert!(
            !candidate_mod.contains(pattern),
            "candidate/mod.rs should not own {pattern}"
        );
    }

    let selection =
        read_workspace_file("apps/aether-gateway/src/dispatch/scheduler/candidate/selection.rs");
    assert!(
        selection.contains("SchedulerRuntimeState"),
        "selection.rs should depend on SchedulerRuntimeState"
    );
    assert!(
        !selection.contains("use crate::{AppState"),
        "selection.rs should not depend on AppState directly"
    );
    assert!(
        !selection.contains("crate::infrastructure::cache::SchedulerAffinityTarget"),
        "selection.rs should not depend on gateway-local SchedulerAffinityTarget"
    );
    assert!(
        selection.contains("enumerate_scheduler_candidates("),
        "selection.rs should delegate candidate enumeration"
    );
    assert!(
        selection.contains("read_candidate_runtime_selection_snapshot("),
        "selection.rs should delegate runtime snapshot loading"
    );
    assert!(
        selection.contains("resolve_scheduler_candidate_selectability("),
        "selection.rs should delegate selectability resolution"
    );
    assert!(
        selection.contains("rank_scheduler_candidates("),
        "selection.rs should delegate final ranking"
    );
    for pattern in [
        "async fn collect_selectable_candidates(",
        "async fn select_minimal_candidate(",
    ] {
        assert!(
            selection.contains(pattern),
            "selection.rs should host internal selection pipeline helper {pattern}"
        );
    }
    for pattern in [
        "fn compare_provider_key_health_order(",
        "fn candidate_provider_key_health_bucket(",
        "fn candidate_provider_key_health_score(",
        "count_recent_active_requests_for_provider(",
        "provider_key_health_score(",
        "provider_key_rpm_allows_request_since(",
        "read_recent_request_candidates(128)",
        "read_provider_concurrent_limits(",
        "read_provider_key_rpm_states(",
        "candidate_is_selectable_with_runtime_state",
        "collect_selectable_candidates_from_keys",
        "auth_api_key_concurrency_limit_reached(",
        "build_provider_concurrent_limit_map(",
        "reorder_candidates_by_scheduler_health",
    ] {
        assert!(
            !selection.contains(pattern),
            "selection.rs should not own {pattern}"
        );
    }

    let runtime =
        read_workspace_file("apps/aether-gateway/src/dispatch/scheduler/candidate/runtime.rs");
    assert!(
        runtime.contains("SchedulerRuntimeState"),
        "candidate/runtime.rs should depend on SchedulerRuntimeState"
    );
    assert!(
        runtime.contains("candidate_is_selectable_with_runtime_state"),
        "candidate/runtime.rs should depend on scheduler selectable predicate helper"
    );
    assert!(
        !runtime.contains("SchedulerAffinityTarget"),
        "candidate/runtime.rs should keep affinity out of runtime eligibility checks"
    );
    assert!(
        runtime.contains("auth_api_key_concurrency_limit_reached("),
        "candidate/runtime.rs should depend on scheduler auth api key concurrency helper"
    );
    assert!(
        runtime.contains("build_provider_concurrent_limit_map"),
        "candidate/runtime.rs should depend on scheduler provider concurrent limit helper"
    );
    assert!(
        runtime.contains("CandidateRuntimeSelectionSnapshot"),
        "candidate/runtime.rs should host runtime snapshot type"
    );
    assert!(
        runtime.contains("read_candidate_runtime_selection_snapshot"),
        "candidate/runtime.rs should host runtime snapshot reader"
    );
    assert!(
        runtime.contains("should_skip_provider_quota"),
        "candidate/runtime.rs should host provider quota skip helper"
    );
    assert!(
        !runtime.contains("AppState"),
        "candidate/runtime.rs should not depend on AppState directly"
    );

    assert!(
        !workspace_file_exists("apps/aether-gateway/src/dispatch/scheduler/candidate/tests.rs"),
        "candidate/tests.rs should be split into themed test modules"
    );
    for path in [
        "apps/aether-gateway/src/dispatch/scheduler/candidate/tests/mod.rs",
        "apps/aether-gateway/src/dispatch/scheduler/candidate/tests/support.rs",
        "apps/aether-gateway/src/dispatch/scheduler/candidate/tests/model.rs",
        "apps/aether-gateway/src/dispatch/scheduler/candidate/tests/affinity.rs",
        "apps/aether-gateway/src/dispatch/scheduler/candidate/tests/selection.rs",
    ] {
        assert!(
            workspace_file_exists(path),
            "candidate test module should exist at {path}"
        );
    }
    let candidate_tests_mod =
        read_workspace_file("apps/aether-gateway/src/dispatch/scheduler/candidate/tests/mod.rs");
    for pattern in [
        "mod support;",
        "mod model;",
        "mod affinity;",
        "mod selection;",
    ] {
        assert!(
            candidate_tests_mod.contains(pattern),
            "candidate tests/mod.rs should declare {pattern}"
        );
    }

    let affinity =
        read_workspace_file("apps/aether-gateway/src/dispatch/scheduler/candidate/affinity.rs");
    let ranking =
        read_workspace_file("apps/aether-gateway/src/dispatch/scheduler/candidate/ranking.rs");
    let resolution =
        read_workspace_file("apps/aether-gateway/src/dispatch/scheduler/candidate/resolution.rs");
    let candidate_runtime_path_source = format!("{affinity}\n{ranking}\n{resolution}");
    assert!(
        affinity.contains("SchedulerRuntimeState"),
        "candidate/affinity.rs should depend on SchedulerRuntimeState"
    );
    assert!(
        candidate_runtime_path_source.contains("aether_scheduling_selection::{")
            && candidate_runtime_path_source.contains("SchedulerAffinityTarget"),
        "scheduler candidate runtime path should depend on scheduler SchedulerAffinityTarget"
    );
    for pattern in [
        "candidate_affinity_hash",
        "matches_affinity_target",
        "candidate_key",
    ] {
        assert!(
            candidate_runtime_path_source.contains(pattern),
            "scheduler candidate runtime path should depend on scheduler affinity helper {pattern}"
        );
    }
    assert!(
        !candidate_runtime_path_source.contains("use crate::AppState"),
        "scheduler candidate runtime path should not depend on AppState directly"
    );
    assert!(
        !candidate_runtime_path_source.contains("crate::infrastructure::cache::SchedulerAffinityTarget"),
        "scheduler candidate runtime path should not depend on gateway-local SchedulerAffinityTarget"
    );
    assert!(
        !candidate_runtime_path_source.contains("use sha2::{Digest, Sha256};"),
        "scheduler candidate runtime path should not own affinity hashing implementation anymore"
    );
    for pattern in [
        "fn compare_affinity_order(",
        "fn candidate_affinity_hash(",
        "fn matches_affinity_target(",
        "fn candidate_key(",
    ] {
        assert!(
            !affinity.contains(pattern),
            "candidate/affinity.rs should not own {pattern}"
        );
    }

    let scheduler_affinity =
        read_workspace_file("apps/aether-gateway/src/dispatch/scheduler/affinity.rs");
    assert!(
        scheduler_affinity.contains("SchedulerRuntimeState"),
        "scheduler/affinity.rs should depend on SchedulerRuntimeState"
    );
    assert!(
        scheduler_affinity.contains("build_scheduler_affinity_cache_key_for_api_key_id"),
        "scheduler/affinity.rs should depend on scheduler affinity cache-key helper"
    );
    assert!(
        scheduler_affinity.contains("pub(crate) fn read_cached_scheduler_affinity_target("),
        "scheduler/affinity.rs should host the external affinity cache lookup"
    );
    assert!(
        scheduler_affinity.contains("SCHEDULER_AFFINITY_TTL"),
        "scheduler/affinity.rs should host the shared affinity ttl"
    );
    assert!(
        !scheduler_affinity.contains("MinimalCandidateSelectionRowSource"),
        "scheduler/affinity.rs should not depend on minimal candidate selection row source"
    );
    assert!(
        !scheduler_affinity.contains("AppState"),
        "scheduler/affinity.rs should not depend on AppState directly"
    );

    assert!(
        !workspace_file_exists("apps/aether-gateway/src/dispatch/scheduler/candidate/model.rs"),
        "scheduler/candidate/model.rs facade should be removed"
    );
    assert!(
        candidate_mod.contains("candidate_supports_required_capability"),
        "candidate/mod.rs should depend directly on scheduler candidate capability helper"
    );
    assert!(
        candidate_mod.contains("normalize_api_format"),
        "candidate/mod.rs should depend directly on scheduler model helper namespace"
    );

    let scheduler_candidate_enumeration =
        read_workspace_file("crates/aether-scheduling/selection/src/candidate/enumeration.rs");
    for forbidden in [
        "apply_scheduler_candidate_ranking",
        "SchedulerRankableCandidate",
        "candidate_affinity_hash",
        "requested_capability_priority_for_candidate_descriptors",
    ] {
        assert!(
            !scheduler_candidate_enumeration.contains(forbidden),
            "scheduler candidate/enumeration.rs should only enumerate theoretical candidates, not rank with {forbidden}"
        );
    }

    let core_candidate_selectability =
        read_workspace_file("crates/aether-scheduling/selection/src/candidate/selectability.rs");
    for forbidden in [
        "apply_scheduler_candidate_ranking",
        "with_affinity_hash",
        "collect_selectable_candidates_from_keys",
        "reorder_candidates_by_scheduler_health",
    ] {
        assert!(
            !core_candidate_selectability.contains(forbidden),
            "scheduler candidate/selectability.rs should only decide selectability, not rank with {forbidden}"
        );
    }

    assert!(
        !workspace_file_exists("crates/aether-scheduling/selection/src/candidate/selection.rs"),
        "scheduler candidate/selection.rs compatibility helper should be removed"
    );

    let affinity_cache =
        read_workspace_file("apps/aether-gateway/src/infrastructure/cache/scheduler_affinity.rs");
    assert!(
        affinity_cache.contains("aether_scheduling_selection::SchedulerAffinityTarget"),
        "scheduler affinity cache should reuse the scheduler's SchedulerAffinityTarget"
    );

    let state_affinity = read_workspace_file("apps/aether-gateway/src/state/affinity.rs");
    assert!(
        state_affinity.contains("aether_scheduling_selection::PROVIDER_KEY_RPM_WINDOW_SECS"),
        "state/affinity.rs should depend directly on scheduler rpm window constant"
    );
    assert!(
        !regex::Regex::new(r"\bscheduler::PROVIDER_KEY_RPM_WINDOW_SECS\b")
            .unwrap()
            .is_match(&state_affinity),
        "state/affinity.rs should not route rpm window constant through crate::dispatch::scheduler"
    );

    let candidate_state =
        read_workspace_file("apps/aether-gateway/src/dispatch/scheduler/state.rs");
    assert!(
        candidate_state.contains("pub(crate) trait SchedulerRuntimeState"),
        "scheduler/state.rs should host SchedulerRuntimeState"
    );
    assert!(
        !candidate_state.contains("MinimalCandidateSelectionRowSource"),
        "scheduler/state.rs should not host MinimalCandidateSelectionRowSource"
    );
    assert!(
        !candidate_state.contains("pub(crate) trait SchedulerCandidateState"),
        "scheduler/state.rs should not keep a merged SchedulerCandidateState wrapper"
    );
    for pattern in [
        "impl MinimalCandidateSelectionRowSource for GatewayDataState",
        "impl MinimalCandidateSelectionRowSource for AppState",
        "impl SchedulerRuntimeState for AppState",
        "async fn read_ranked_minimal_candidate_selection(",
    ] {
        assert!(
            !candidate_state.contains(pattern),
            "scheduler/state.rs should not host {pattern} anymore"
        );
    }

    let candidate_selection =
        read_workspace_file("apps/aether-gateway/src/data/candidate_selection.rs");
    assert!(
        candidate_selection.contains("pub(crate) trait MinimalCandidateSelectionRowSource"),
        "data/candidate_selection.rs should host MinimalCandidateSelectionRowSource"
    );
    assert!(
        candidate_selection.contains("pub(crate) async fn read_requested_model_rows("),
        "data/candidate_selection.rs should host requested-model row lookup"
    );
    assert!(
        candidate_selection.contains(
            "pub(crate) async fn enumerate_minimal_candidate_selection_with_required_capabilities(",
        ),
        "data/candidate_selection.rs should host minimal candidate enumeration builder"
    );
    assert!(
        candidate_selection
            .contains("pub(crate) async fn read_global_model_names_for_required_capability("),
        "data/candidate_selection.rs should host capability model-name lookup"
    );
    assert!(
        candidate_selection.contains("resolve_requested_global_model_name"),
        "data/candidate_selection.rs should depend on scheduler requested-model resolver"
    );
    assert!(
        !candidate_selection.contains("read_ranked_minimal_candidate_selection"),
        "data/candidate_selection.rs should not host ranked candidate selection compatibility readers"
    );
    assert!(
        !candidate_selection.contains("build_ranked_minimal_candidate_selection"),
        "data/candidate_selection.rs should not depend on scheduler ranked minimal candidate builder"
    );
    assert!(
        candidate_selection.contains("collect_global_model_names_for_required_capability"),
        "data/candidate_selection.rs should depend on scheduler capability model-name collector"
    );
    assert!(
        candidate_selection.contains("auth_constraints_allow_api_format"),
        "data/candidate_selection.rs should depend on scheduler auth api-format helper"
    );
    assert!(
        candidate_selection.contains("GatewayAuthApiKeySnapshot"),
        "data/candidate_selection.rs should depend on GatewayAuthApiKeySnapshot for auth gating"
    );
    for pattern in [
        "impl MinimalCandidateSelectionRowSource for GatewayDataState",
        "impl MinimalCandidateSelectionRowSource for AppState",
        "SchedulerRuntimeState",
    ] {
        assert!(
            !candidate_selection.contains(pattern),
            "data/candidate_selection.rs should not host {pattern}"
        );
    }

    let candidate_mod =
        read_workspace_file("apps/aether-gateway/src/dispatch/scheduler/candidate/mod.rs");
    for pattern in [
        "use crate::{AppState, GatewayError};",
        "state: &AppState,",
        "state: &impl SchedulerCandidateState",
    ] {
        assert!(
            !candidate_mod.contains(pattern),
            "candidate/mod.rs should not hard-code AppState boundary {pattern}"
        );
    }
    for pattern in [
        "selection_row_source: &(impl MinimalCandidateSelectionRowSource + Sync)",
        "runtime_state: &impl SchedulerRuntimeState",
    ] {
        assert!(
            candidate_mod.contains(pattern),
            "candidate/mod.rs should expose split scheduler boundaries via {pattern}"
        );
    }

    let planner_candidate_ranking = read_workspace_file(
        "apps/aether-gateway/src/execution/serving/planner/candidate_ranking.rs",
    );
    assert!(
        planner_candidate_ranking.contains("use aether_scheduling_selection::{")
            && planner_candidate_ranking.contains("SchedulerMinimalCandidateSelectionCandidate"),
        "planner/candidate_ranking.rs should depend directly on scheduler minimal candidate DTO"
    );
    assert!(
        !planner_candidate_ranking
            .contains("crate::dispatch::scheduler::SchedulerMinimalCandidateSelectionCandidate"),
        "planner/candidate_ranking.rs should not depend on scheduler candidate DTO re-export"
    );

    let request_candidate_runtime = read_gateway_production_module("dispatch/candidates/runtime");
    assert!(
        request_candidate_runtime.contains("SchedulerMinimalCandidateSelectionCandidate"),
        "dispatch/candidates/runtime should depend directly on scheduler minimal candidate DTO"
    );
    assert!(
        !request_candidate_runtime
            .contains("crate::dispatch::scheduler::SchedulerMinimalCandidateSelectionCandidate"),
        "dispatch/candidates/runtime should not depend on scheduler candidate DTO re-export"
    );

    let state_integrations = read_workspace_file("apps/aether-gateway/src/state/integrations.rs");
    assert!(
        !state_integrations.contains("impl MinimalCandidateSelectionRowSource for AppState"),
        "state/integrations.rs should not host MinimalCandidateSelectionRowSource for AppState anymore"
    );
    assert!(
        state_integrations.contains("impl SchedulerRuntimeState for AppState"),
        "state/integrations.rs should host SchedulerRuntimeState for AppState"
    );
    assert!(
        !state_integrations.contains("async fn read_ranked_minimal_candidate_selection("),
        "state/integrations.rs should not re-host scheduler minimal candidate bridge anymore"
    );

    let data_state_integrations =
        read_workspace_file("apps/aether-gateway/src/data/repositories/integrations.rs");
    assert!(
        data_state_integrations
            .contains("impl MinimalCandidateSelectionRowSource for GatewayDataState"),
        "data/repositories/integrations.rs should host MinimalCandidateSelectionRowSource for GatewayDataState"
    );
}

#[test]
fn gateway_request_audit_bundle_type_is_owned_by_aether_data() {
    let usage_http = read_workspace_file("apps/aether-gateway/src/usage/http.rs");
    assert!(
        usage_http.contains("aether_data_runtime::repository::audit::RequestAuditBundle"),
        "usage/http.rs should depend on aether-data-runtime request audit bundle type"
    );
    assert!(
        usage_http.contains("aether_data_contracts::repository::usage::StoredRequestUsageAudit"),
        "usage/http.rs should depend on aether-data-contracts usage audit type"
    );

    let auth_api_keys =
        read_workspace_file("apps/aether-gateway/src/state/runtime/auth/api_keys.rs");
    assert!(
        !auth_api_keys.contains("aether_data_runtime::repository::audit::RequestAuditBundle"),
        "state/runtime/auth/api_keys.rs should not keep request audit bundle read wrapper anymore"
    );
    assert!(
        !auth_api_keys.contains("aether_data_runtime::repository::usage::StoredRequestUsageAudit"),
        "state/runtime/auth/api_keys.rs should not keep usage audit read wrapper anymore"
    );

    let usage_mod = read_workspace_file("apps/aether-gateway/src/usage/mod.rs");
    for pattern in ["mod bundle;", "mod read;"] {
        assert!(
            !usage_mod.contains(pattern),
            "usage/mod.rs should not keep local audit compatibility modules {pattern}"
        );
    }

    let audit_types =
        read_workspace_file("crates/aether-data/runtime/src/repository/audit/types.rs");
    for pattern in [
        "pub struct RequestAuditBundle",
        "pub trait RequestAuditReader",
        "pub async fn read_request_audit_bundle(",
    ] {
        assert!(
            audit_types.contains(pattern),
            "aether-data-runtime request audit module should own {pattern}"
        );
    }
}

#[test]
fn request_candidate_runtime_paths_depend_on_scheduler_core() {
    let clock = read_workspace_file("apps/aether-gateway/src/infrastructure/clock.rs");
    let request_candidate_runtime = read_gateway_production_module("dispatch/candidates/runtime");
    assert!(
        request_candidate_runtime.contains("aether_scheduling_selection"),
        "dispatch/candidates/runtime should depend on aether-scheduling-selection"
    );
    assert!(
        request_candidate_runtime.contains("RequestCandidateRuntimeReader"),
        "dispatch/candidates/runtime should depend on RequestCandidateRuntimeReader"
    );
    assert!(
        request_candidate_runtime.contains("RequestCandidateRuntimeWriter"),
        "dispatch/candidates/runtime should depend on RequestCandidateRuntimeWriter"
    );
    for pattern in [
        "parse_request_candidate_report_context",
        "resolve_report_request_candidate_slot_from_candidates",
        "build_execution_request_candidate_seed",
        "finalize_execution_request_candidate_report_context",
        "build_local_request_candidate_status_record",
        "build_report_request_candidate_status_record",
        "persist_available_local_candidate",
        "persist_skipped_local_candidate",
        "build_locally_actionable_report_context_from_request_candidate",
        "resolve_locally_actionable_request_candidate_report_context",
    ] {
        assert!(
            request_candidate_runtime.contains(pattern),
            "dispatch/candidates/runtime should depend on shared helper {pattern}"
        );
    }
    for pattern in [
        "fn match_existing_report_candidate(",
        "fn next_candidate_index(",
        "fn build_report_candidate_extra_data(",
        "fn is_terminal_candidate_status(",
        "parse_report_context(report_context)?",
        "let mut context = report_context",
        "context.insert(\"request_id\"",
        "use crate::AppState",
        "pub(crate) use aether_scheduling_selection::execution_error_details",
        "pub(crate) fn current_unix_secs()",
    ] {
        assert!(
            !request_candidate_runtime.contains(pattern),
            "dispatch/candidates/runtime should not own {pattern}"
        );
    }
    assert!(
        request_candidate_runtime.contains("pub(crate) trait RequestCandidateRuntimeReader"),
        "dispatch/candidates/runtime should host RequestCandidateRuntimeReader"
    );
    assert!(
        request_candidate_runtime.contains("pub(crate) trait RequestCandidateRuntimeWriter"),
        "dispatch/candidates/runtime should host RequestCandidateRuntimeWriter"
    );
    assert!(
        !request_candidate_runtime.contains("impl RequestCandidateRuntimeReader for AppState"),
        "dispatch/candidates/runtime should not host AppState reader impl anymore"
    );
    assert!(
        !request_candidate_runtime.contains("impl RequestCandidateRuntimeWriter for AppState"),
        "dispatch/candidates/runtime should not host AppState writer impl anymore"
    );
    assert!(
        clock.contains("pub(crate) fn current_unix_secs()"),
        "clock.rs should host current_unix_secs"
    );

    let state_integrations = read_workspace_file("apps/aether-gateway/src/state/integrations.rs");
    assert!(
        state_integrations.contains("impl RequestCandidateRuntimeReader for AppState"),
        "state/integrations.rs should host RequestCandidateRuntimeReader for AppState"
    );
    assert!(
        state_integrations.contains("impl RequestCandidateRuntimeWriter for AppState"),
        "state/integrations.rs should host RequestCandidateRuntimeWriter for AppState"
    );
}

#[test]
fn gateway_data_state_does_not_depend_on_scheduler_candidate_selection() {
    let state_mod = read_workspace_file("apps/aether-gateway/src/data/repositories/mod.rs");
    let state_runtime = read_workspace_file("apps/aether-gateway/src/data/repositories/runtime.rs");
    let runtime_mod = read_workspace_file("apps/aether-gateway/src/state/runtime/mod.rs");
    let auth_api_keys =
        read_workspace_file("apps/aether-gateway/src/state/runtime/auth/api_keys.rs");

    assert!(
        !state_mod.contains("read_ranked_minimal_candidate_selection"),
        "data/repositories/mod.rs should not import scheduler candidate selection entrypoints"
    );
    assert!(
        !state_runtime.contains("pub(crate) async fn read_ranked_minimal_candidate_selection("),
        "data/repositories/runtime.rs should not own scheduler minimal candidate derived read"
    );
    assert!(
        !auth_api_keys.contains("read_ranked_minimal_candidate_selection("),
        "state/runtime/auth/api_keys.rs should not keep scheduler minimal candidate wrapper anymore"
    );
    for pattern in [
        "pub(crate) async fn read_request_candidate_trace(",
        "pub(crate) async fn read_decision_trace(",
        "pub(crate) async fn read_request_usage_audit(",
        "pub(crate) async fn find_request_usage_by_id(",
        "pub(crate) async fn read_request_audit_bundle(",
        "pub(crate) async fn read_auth_api_key_snapshot(",
        "pub(crate) async fn read_auth_api_key_snapshots_by_ids(",
        "pub(crate) async fn read_auth_api_key_snapshot_by_key_hash(",
    ] {
        assert!(
            !auth_api_keys.contains(pattern),
            "state/runtime/auth/api_keys.rs should not keep low-value data read wrapper {pattern}"
        );
    }
    assert!(
        !runtime_mod.contains("mod audit;"),
        "state/runtime/mod.rs should not keep legacy audit runtime wiring"
    );
}

#[test]
fn model_fetch_runtime_paths_depend_on_shared_crates_not_local_pure_helpers() {
    let runtime = read_workspace_file("apps/aether-gateway/src/providers/model_fetch/runtime.rs");
    assert!(
        runtime.contains("aether_provider_models"),
        "model_fetch/runtime.rs should depend on aether_provider_models"
    );
    assert!(
        runtime.contains("ModelFetchRuntimeState"),
        "model_fetch/runtime.rs should depend on ModelFetchRuntimeState"
    );
    assert!(
        read_workspace_file("apps/aether-gateway/src/providers/model_fetch/runtime/tests.rs")
            .contains("build_models_fetch_execution_plan(&state, &transport)"),
        "model_fetch runtime tests must exercise the shared models fetch plan builder"
    );
    for pattern in [
        "fn apply_model_filters(",
        "fn aggregate_models_for_cache(",
        "fn build_models_fetch_url(",
        "fn build_models_fetch_execution_plan(",
        "fn parse_models_response(",
        "fn select_models_fetch_endpoint(",
        "fn model_fetch_interval_minutes(",
        "fn resolve_models_fetch_auth(",
        "state.data.has_provider_catalog_reader()",
        "execute_execution_runtime_sync_plan(state, None, &plan)",
        "execute_sync_plan(state, None, &plan)",
        "resolve_local_standard_auth(",
        "resolve_local_gemini_auth(",
        "resolve_local_openai_bearer_auth(",
        "resolve_local_vertex_api_key_query_auth(",
        "apply_local_header_rules(",
        "ensure_upstream_auth_header(",
    ] {
        assert!(
            !runtime.contains(pattern),
            "model_fetch/runtime.rs should not own {pattern}"
        );
    }

    assert!(
        runtime.contains("sync_provider_model_whitelist_associations"),
        "model_fetch/runtime.rs should call shared whitelist sync helper"
    );
    assert!(
        !runtime.contains("mod association_sync;"),
        "model_fetch/runtime.rs should not keep a local association_sync module"
    );
    assert!(
        !runtime.contains("fn sync_provider_model_whitelist_associations("),
        "model_fetch/runtime.rs should not own whitelist sync logic"
    );

    let runtime_state =
        read_workspace_file("apps/aether-gateway/src/providers/model_fetch/runtime/state.rs");
    assert!(
        runtime_state.contains("pub(crate) trait ModelFetchRuntimeState"),
        "model_fetch/runtime/state.rs should host the runtime state trait definition"
    );
    for pattern in [
        "impl ModelFetchTransportRuntime for AppState",
        "impl ModelFetchRuntimeState for AppState",
        "impl ModelFetchAssociationStore for AppState",
    ] {
        assert!(
            !runtime_state.contains(pattern),
            "model_fetch/runtime/state.rs should not host {pattern} anymore"
        );
    }

    let state_integrations = read_workspace_file("apps/aether-gateway/src/state/integrations.rs");
    for pattern in [
        "impl provider_transport::TransportTunnelAffinityLookup for AppState",
        "impl ModelFetchTransportRuntime for AppState",
        "impl ModelFetchRuntimeState for AppState",
        "impl ModelFetchAssociationStore for AppState",
    ] {
        assert!(
            state_integrations.contains(pattern),
            "state/integrations.rs should host {pattern}"
        );
    }

    let app_state = read_workspace_file("apps/aether-gateway/src/state/app.rs");
    assert!(
        !app_state.contains("impl provider_transport::TransportTunnelAffinityLookup for AppState"),
        "state/app.rs should not host provider transport integration impls anymore"
    );

    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root should resolve");
    let association_sync_path = workspace_root
        .join("apps/aether-gateway/src/providers/model_fetch/runtime/association_sync.rs");
    assert!(
        !association_sync_path.exists(),
        "model_fetch/runtime/association_sync.rs should be removed after extraction"
    );
}

#[test]
fn video_task_helpers_depend_on_shared_core_crate() {
    let types = read_workspace_file("apps/aether-gateway/src/background/video_tasks/types.rs");
    assert!(
        types.contains("aether_video_tasks"),
        "video_tasks/types.rs should depend on aether-video-tasks"
    );
    for pattern in [
        "pub(crate) struct LocalVideoTaskTransport",
        "pub(crate) struct LocalVideoTaskPersistence",
        "pub(crate) struct OpenAiVideoTaskSeed",
        "pub(crate) struct GeminiVideoTaskSeed",
        "pub(crate) enum LocalVideoTaskSnapshot",
    ] {
        assert!(
            !types.contains(pattern),
            "video_tasks/types.rs should not own {pattern}"
        );
    }

    let entry = read_workspace_file("apps/aether-gateway/src/background/video_tasks/mod.rs");
    assert!(entry.contains("use aether_video_tasks::"));
    assert!(!entry.contains("mod helpers;"));
    assert!(!entry.contains("mod transport;"));
    assert!(!entry.contains("transport_from_provider_transport"));
    let gateway = read_gateway_production_module("background/video_tasks");
    for pattern in [
        "fn context_text(",
        "fn context_u64(",
        "fn request_body_text(",
        "fn request_body_string(",
        "fn request_body_u32(",
        "fn extract_openai_task_id_from_path(",
        "fn extract_gemini_short_id_from_path(",
        "fn extract_openai_task_id_from_cancel_path(",
        "fn extract_openai_task_id_from_remix_path(",
        "fn extract_openai_task_id_from_content_path(",
        "fn extract_gemini_short_id_from_cancel_path(",
        "fn resolve_video_task_read_lookup_key(",
        "fn resolve_video_task_hydration_lookup_key(",
        "fn current_unix_timestamp_secs(",
        "fn generate_local_short_id(",
        "fn non_empty_owned(",
    ] {
        assert!(
            !gateway.contains(pattern),
            "video_tasks should use the video task library for {pattern}"
        );
    }
}

#[test]
fn video_task_store_depends_on_shared_core_crate() {
    let store = read_workspace_file("apps/aether-gateway/src/background/video_tasks/store.rs");
    assert!(
        store.contains("aether_video_tasks"),
        "video_tasks/store.rs should depend on aether-video-tasks"
    );
    for pattern in [
        "trait VideoTaskStore",
        "struct InMemoryVideoTaskStore",
        "struct FileVideoTaskStore",
        "mod backend;",
        "mod registry;",
    ] {
        assert!(
            !store.contains(pattern),
            "video_tasks/store.rs should not own {pattern}"
        );
    }
}

#[test]
fn video_task_service_depends_on_shared_core_crate() {
    let service = read_workspace_file("apps/aether-gateway/src/background/video_tasks/service.rs");
    assert!(
        service.contains("aether_video_tasks::VideoTaskService"),
        "video_tasks/service.rs should wrap shared VideoTaskService"
    );
    for pattern in [
        "truth_source_mode:",
        "store:",
        "mod follow_up;",
        "mod lifecycle;",
        "mod read;",
        "mod refresh;",
    ] {
        assert!(
            !service.contains(pattern),
            "video_tasks/service.rs should not own {pattern}"
        );
    }
}

#[test]
fn video_task_state_is_split_between_data_and_runtime_crates() {
    let store = read_workspace_file("apps/aether-gateway/src/background/video_tasks/store.rs");
    assert!(
        store.contains("aether_video_tasks"),
        "video_tasks/store.rs should keep runtime store ownership in aether-video-tasks"
    );
    assert!(
        !store.contains("aether_data_runtime::repository::video_tasks"),
        "video_tasks/store.rs should not own persistent video task repository types"
    );

    let state_video = read_workspace_file("apps/aether-gateway/src/state/video.rs");
    assert!(
        state_video.contains("aether_data_contracts::repository::video_tasks::"),
        "state/video.rs should use aether-data-contracts video task repository types for persistence"
    );
    assert!(
        state_video.contains("reconstruct_local_video_task_snapshot"),
        "state/video.rs should reuse shared runtime snapshot reconstruction"
    );
    for pattern in [
        "InMemoryVideoTaskStore",
        "FileVideoTaskStore",
        "trait VideoTaskStore",
    ] {
        assert!(
            !state_video.contains(pattern),
            "state/video.rs should not own runtime store implementation {pattern}"
        );
    }
}

#[test]
fn data_backed_video_task_rebuild_uses_shared_provider_transport() {
    let state_video = read_workspace_file("apps/aether-gateway/src/state/video.rs");
    assert!(
        state_video.contains("reconstruct_local_video_task_snapshot"),
        "state/video.rs should rebuild snapshots through shared provider transport helper"
    );
    assert!(
        state_video.contains("resolve_video_task_hydration_lookup_key"),
        "state/video.rs should resolve hydrate lookup through shared video task helper"
    );
    assert!(
        !state_video.contains(
            "impl crate::provider_transport::VideoTaskTransportSnapshotLookup for AppState"
        ),
        "state/video.rs should not host video task transport lookup integration impl anymore"
    );
    assert!(
        !state_video.contains("resolve_local_video_task_transport"),
        "state/video.rs should not manually rebuild local video transport"
    );
    for pattern in [
        "extract_openai_task_id_from_path(",
        "extract_openai_task_id_from_cancel_path(",
        "extract_openai_task_id_from_remix_path(",
        "extract_openai_task_id_from_content_path(",
        "extract_gemini_short_id_from_path(",
        "extract_gemini_short_id_from_cancel_path(",
    ] {
        assert!(
            !state_video.contains(pattern),
            "state/video.rs should not inline path extractor {pattern}"
        );
    }
    assert!(
        !state_video.contains("self.data\n            .read_provider_transport_snapshot"),
        "state/video.rs should not inline provider transport snapshot reads in the rebuild path"
    );

    let video_mod = read_workspace_file("apps/aether-gateway/src/background/video_tasks/mod.rs");
    assert!(
        !video_mod.contains("transport_from_provider_transport"),
        "video_tasks/mod.rs should not export a local provider transport bridge"
    );

    let state_integrations = read_workspace_file("apps/aether-gateway/src/state/integrations.rs");
    assert!(
        state_integrations
            .contains("impl provider_transport::VideoTaskTransportSnapshotLookup for AppState"),
        "state/integrations.rs should host VideoTaskTransportSnapshotLookup for AppState"
    );

    let data_video = read_workspace_file("apps/aether-gateway/src/data/repositories/runtime.rs");
    assert!(
        data_video.contains("aether_video_tasks"),
        "data/repositories/runtime.rs should depend on aether-video-tasks"
    );
    assert!(
        data_video.contains("read_data_backed_video_task_response"),
        "data/repositories/runtime.rs should delegate data-backed read orchestration to shared video task helper"
    );
    for pattern in [
        "read_openai_video_task_response(",
        "read_gemini_video_task_response(",
        "resolve_video_task_read_lookup_key",
        "map_openai_stored_task_to_read_response",
        "map_gemini_stored_task_to_read_response",
    ] {
        assert!(
            !data_video.contains(pattern),
            "data/repositories/runtime.rs should not own data-backed video read orchestration {pattern}"
        );
    }

    let video_read_side = read_workspace_file("crates/aether-video-tasks/src/read_side.rs");
    for pattern in [
        "pub trait StoredVideoTaskReadSide",
        "pub async fn read_data_backed_video_task_response(",
        "resolve_video_task_read_lookup_key",
        "map_openai_stored_task_to_read_response",
        "map_gemini_stored_task_to_read_response",
    ] {
        assert!(
            video_read_side.contains(pattern),
            "aether-video-tasks read_side.rs should own {pattern}"
        );
    }

    let gateway_data_mod = read_workspace_file("apps/aether-gateway/src/data/mod.rs");
    for pattern in ["mod openai;", "mod gemini;", "mod video_tasks;"] {
        assert!(
            !gateway_data_mod.contains(pattern),
            "data/mod.rs should not keep local video task projection wrapper {pattern}"
        );
    }
}

#[test]
fn provider_transport_cache_helpers_live_in_shared_crate() {
    let state_cache = read_workspace_file("apps/aether-gateway/src/state/cache.rs");
    assert!(
        state_cache.contains("pub(crate) struct CachedProviderTransportSnapshot"),
        "state/cache.rs should keep the app-local cached snapshot wrapper"
    );
    for pattern in [
        "struct ProviderTransportSnapshotCacheKey",
        "fn provider_transport_snapshot_looks_refreshed(",
    ] {
        assert!(
            !state_cache.contains(pattern),
            "state/cache.rs should not own provider transport cache helper {pattern}"
        );
    }

    let state_mod = read_workspace_file("apps/aether-gateway/src/state/mod.rs");
    assert!(
        state_mod.contains("super::provider_transport::ProviderTransportSnapshotCacheKey"),
        "state/mod.rs should re-export ProviderTransportSnapshotCacheKey from shared provider transport"
    );
    assert!(
        state_mod
            .contains("crate::provider_transport::provider_transport_snapshot_looks_refreshed"),
        "state/mod.rs should import refresh detection from shared provider transport"
    );

    let transport_cache = read_workspace_file("crates/aether-provider/transport/src/cache.rs");
    for pattern in [
        "pub struct ProviderTransportSnapshotCacheKey",
        "pub fn provider_transport_snapshot_looks_refreshed(",
    ] {
        assert!(
            transport_cache.contains(pattern),
            "aether-provider-transport cache helper should own {pattern}"
        );
    }
}

#[test]
fn gateway_provider_transport_transition_copies_are_removed() {
    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root should resolve");
    let transition_dir = workspace_root.join("apps/aether-gateway/src/provider_transport");
    if !transition_dir.exists() {
        return;
    }
    let mut rust_files = Vec::new();
    collect_rust_files(&transition_dir, &mut rust_files);
    assert!(
        rust_files.is_empty(),
        "apps/aether-gateway/src/provider_transport should not retain Rust transition copies after provider transport extraction"
    );
}

#[test]
fn gateway_billing_and_settlement_runtime_transition_copies_are_removed() {
    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root should resolve");

    for relative in [
        "apps/aether-gateway/src/billing_runtime",
        "apps/aether-gateway/src/settlement_runtime",
    ] {
        let transition_dir = workspace_root.join(relative);
        if !transition_dir.exists() {
            continue;
        }
        let mut rust_files = Vec::new();
        collect_rust_files(&transition_dir, &mut rust_files);
        assert!(
            rust_files.is_empty(),
            "{relative} should not retain Rust transition copies after usage extraction"
        );
    }
}

#[test]
fn usage_reporting_does_not_log_raw_report_context() {
    let source = read_workspace_file("apps/aether-gateway/src/usage/reporting/mod.rs");
    assert!(
        !source.contains("report_context = ?payload.report_context"),
        "usage/reporting/mod.rs should not log raw report_context"
    );
}

#[test]
fn proxy_registration_client_does_not_log_raw_management_response_body() {
    let source = read_workspace_file("apps/aether-tunnel/src/registration/client.rs");
    assert!(
        !source.contains("error!(body = %text"),
        "registration/client.rs should not log raw management response bodies"
    );
    assert!(
        !source.contains("register failed (HTTP {}): {}"),
        "registration/client.rs should not bubble raw register response bodies into logs"
    );
    assert!(
        !source.contains("unregister failed: {}"),
        "registration/client.rs should not bubble raw unregister response bodies into logs"
    );
}

#[test]
fn hotspot_modules_do_not_log_sensitive_payload_like_fields() {
    let patterns = [
        "report_context = ?",
        "payload = ?",
        "headers = ?",
        "original_request_body = ?",
        "provider_request_body = ?",
        "request_body = ?",
        "response_body = ?",
    ];

    for root in [
        "src/execution/serving",
        "src/execution/runtime",
        "src/usage",
        "src/background/async_task",
    ] {
        assert_no_sensitive_log_patterns(root, &patterns);
    }
}

#[test]
fn identity_oauth_does_not_persist_raw_userinfo_claims() {
    let source = read_workspace_file("apps/aether-gateway/src/providers/oauth/identity_repo.rs");
    assert!(
        !source.contains("claims.raw"),
        "identity OAuth must persist only dedicated claim fields, never raw userinfo JSON"
    );
}

#[test]
fn gateway_does_not_log_raw_request_queries_or_credential_bearing_urls() {
    let patterns = [
        "request_query_string = %",
        "request_query_string = ?",
        "request_path_and_query = %request_context.request_path_and_query()",
        "request_path_and_query = ?request_context.request_path_and_query()",
        "upstream_url = %",
        "upstream_url = ?",
        "plan_url = %",
        "plan_url = ?",
        "token_url = %",
        "token_url = ?",
        "endpoint_base_url = %",
        "endpoint_base_url = ?",
        "url = %plan.url",
        "url = ?plan.url",
    ];

    for root in [
        "src/execution/serving",
        "src/execution/runtime",
        "src/api/handlers",
        "src/background/maintenance",
        "src/providers/oauth",
        "src/state",
    ] {
        assert_no_sensitive_log_patterns(root, &patterns);
    }

    let provider_transport_root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/aether-provider/transport/src");
    let mut provider_transport_files = Vec::new();
    collect_rust_files(&provider_transport_root, &mut provider_transport_files);
    let violations = provider_transport_files
        .into_iter()
        .filter_map(|path| {
            let source = std::fs::read_to_string(&path).expect("source file should be readable");
            let hits = patterns
                .iter()
                .filter(|pattern| source.contains(**pattern))
                .copied()
                .collect::<Vec<_>>();
            (!hits.is_empty()).then(|| format!("{} -> {}", path.display(), hits.join(", ")))
        })
        .collect::<Vec<_>>();
    assert!(
        violations.is_empty(),
        "provider transport must log URL origins/hosts instead of raw URLs or queries:\n{}",
        violations.join("\n")
    );
}

#[test]
fn execution_runtime_video_finalize_paths_depend_on_shared_video_task_core() {
    let response =
        read_workspace_file("apps/aether-gateway/src/execution/runtime/sync/execution/response.rs");
    for pattern in [
        "build_local_sync_finalize_read_response",
        "resolve_local_sync_error_background_report_kind",
        "resolve_local_sync_success_background_report_kind",
    ] {
        assert!(
            response.contains(pattern),
            "execution/runtime response path should depend on shared video helper {pattern}"
        );
    }
    for pattern in [
        "fn resolve_local_sync_success_background_report_kind(",
        "fn resolve_local_sync_error_background_report_kind(",
        "\"openai_video_delete_sync_success\"",
        "\"openai_video_cancel_sync_success\"",
        "\"gemini_video_cancel_sync_success\"",
        "\"openai_video_create_sync_error\"",
        "\"openai_video_remix_sync_error\"",
        "\"gemini_video_create_sync_error\"",
    ] {
        assert!(
            !response.contains(pattern),
            "execution/runtime response path should not own video finalize mapping {pattern}"
        );
    }

    let internal_gateway =
        read_workspace_file("apps/aether-gateway/src/api/handlers/internal/gateway_helpers.rs");
    assert!(
        internal_gateway.contains("build_local_sync_finalize_request_path"),
        "internal gateway finalize path should depend on shared video finalize request-path helper"
    );
    for pattern in [
        "build_internal_finalize_video_plan",
        "infer_internal_finalize_signature",
        "resolve_internal_finalize_route",
    ] {
        assert!(
            internal_gateway.contains(pattern),
            "internal gateway finalize path should depend on shared helper {pattern}"
        );
    }
    assert!(
        !internal_gateway.contains("fn build_internal_finalize_video_request_path("),
        "internal gateway finalize path should not own local finalize request-path builder"
    );
    assert!(
        !internal_gateway.contains("fn build_internal_finalize_video_plan("),
        "internal gateway finalize path should not own local finalize video plan builder"
    );
    assert!(
        !internal_gateway.contains("fn infer_internal_finalize_signature("),
        "internal gateway finalize path should not own local finalize signature inference"
    );
}

#[test]
fn ai_serving_runtime_kiro_wrapper_is_facade_only() {
    for path in [
        "apps/aether-gateway/src/execution/serving/runtime/mod.rs",
        "apps/aether-gateway/src/execution/serving/runtime/provider_types.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/mod.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/antigravity/mod.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/claude/mod.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/claude_code/mod.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/gemini/mod.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/generic_oauth.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/kiro/mod.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/openai/mod.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/vertex/mod.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/kiro/auth.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/kiro/converter.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/kiro/credentials.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/kiro/headers.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/kiro/policy.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/kiro/refresh.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/kiro/request.rs",
        "apps/aether-gateway/src/execution/serving/runtime/adapters/kiro/url.rs",
    ] {
        assert!(
            !workspace_file_exists(path),
            "{path} should be removed once gateway ai_serving runtime adapter ownership is flattened into adaptation/provider_transport facades"
        );
    }

    let adaptation_mod =
        read_workspace_file("apps/aether-gateway/src/execution/serving/adaptation/mod.rs");
    assert!(
        adaptation_mod.contains("pub(crate) use kiro::KiroToClaudeCliStreamState;"),
        "adaptation/mod.rs should own KiroToClaudeCliStreamState export after runtime facade removal"
    );
}
