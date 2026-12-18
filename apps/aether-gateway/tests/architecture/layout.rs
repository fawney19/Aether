//! Keep the domain layout enforceable without depending on file sizes or line numbers.

use super::*;
use std::collections::BTreeSet;

mod syntax;
mod workspace;

#[test]
fn gateway_root_registers_only_domain_entry_points() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let entries: BTreeSet<_> = fs::read_dir(src)
        .unwrap()
        .map(|item| item.unwrap().file_name().into_string().unwrap())
        .filter(|item| !item.starts_with('.'))
        .collect();
    let allowed: BTreeSet<_> = [
        "lib.rs",
        "main.rs",
        "error.rs",
        "bin",
        "bootstrap",
        "testkit",
        "tests",
        "error",
        "admission",
        "api",
        "background",
        "data",
        "dispatch",
        "execution",
        "identity",
        "infrastructure",
        "observability",
        "privacy",
        "providers",
        "state",
        "usage",
        "wallet",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let unknown: Vec<_> = entries.difference(&allowed).collect();
    assert!(
        unknown.is_empty(),
        "place new functionality in its owning domain: {unknown:?}"
    );
    let lib = read_workspace_file("apps/aether-gateway/src/lib.rs");
    for domain in [
        "identity",
        "admission",
        "dispatch",
        "execution",
        "wallet",
        "usage",
    ] {
        assert!(
            lib.contains(&format!("mod {domain};")),
            "missing {domain} domain"
        );
    }
}

fn forbid_in_production(root: &str, patterns: &[&str]) {
    let files = collect_workspace_rust_files(root);
    let mut scanned = 0;
    for path in files.iter().filter(|path| !is_test_path(path)) {
        scanned += 1;
        let source = fs::read_to_string(path).unwrap();
        for pattern in patterns {
            assert!(
                !source.contains(pattern),
                "{} must not depend on {pattern}",
                path.display()
            );
        }
    }
    assert!(scanned > 0, "no production modules under {root}");
}

#[test]
fn dispatch_and_identity_are_independent_of_management_handlers() {
    for domain in ["dispatch", "identity", "admission", "wallet"] {
        forbid_in_production(
            &format!("apps/aether-gateway/src/{domain}"),
            &[
                "aether_admin::",
                "api::handlers",
                "api::admin_api",
                "AdminAppState",
                "sqlx::",
            ],
        );
    }
    forbid_in_production(
        "apps/aether-gateway/src/dispatch",
        &[
            "crate::wallet::",
            "aether_wallet::",
            "aether_billing::",
            "aether_billing_pricing::",
        ],
    );
    forbid_in_production(
        "apps/aether-gateway/src/dispatch/candidates",
        &[
            "AppState",
            "crate::execution::",
            "crate::api::",
            "crate::identity::",
        ],
    );
}

#[test]
fn pool_scheduling_does_not_request_an_admin_snapshot() {
    let scheduler = read_workspace_file("apps/aether-gateway/src/dispatch/pool_scheduler.rs")
        + &read_gateway_production_module("dispatch/pool_scheduler");
    assert!(scheduler.contains("read_provider_pool_scheduling_runtime_state("));
    for full_scan in [
        "read_admin_provider_pool_runtime_state(",
        "list_provider_catalog_keys_by_provider_ids(",
    ] {
        assert!(
            !scheduler.contains(full_scan),
            "scheduling must stay page-scoped: {full_scan}"
        );
    }
    forbid_in_production(
        "crates/aether-scheduling/runtime/src",
        &[
            "AppState",
            "crate::execution::",
            "crate::api::",
            "crate::background::",
        ],
    );
}

#[test]
fn stream_execution_delegates_pricing_and_persistence() {
    forbid_in_production(
        "apps/aether-gateway/src/execution/runtime/stream/execution",
        &[
            "sqlx::",
            "aether_billing::",
            "aether_billing_pricing::",
            "aether_wallet::",
            "crate::wallet::",
            "allocate_quota(",
            "reserve_usage_policy_cost(",
        ],
    );
}

#[test]
fn usage_event_builders_are_independent_of_queues_and_settlement() {
    let forbidden = [
        "sqlx::",
        "crate::runtime::",
        "crate::queue::",
        "crate::settlement::",
        "crate::worker::",
        "UsageQueue",
        "UsageRuntime",
        "UsageSettlementWriter",
        "aether_wallet::",
        "aether_billing::",
    ];
    forbid_in_production("crates/aether-usage/runtime/src/write", &forbidden);
    let entry = read_workspace_file("crates/aether-usage/runtime/src/write.rs");
    for pattern in forbidden {
        assert!(
            !entry.contains(pattern),
            "write.rs must not depend on {pattern}"
        );
    }
}

#[test]
fn usage_read_queries_and_row_mapping_do_not_depend_on_mutations() {
    let usage = "crates/aether-data/adapters/postgres/src/usage";
    for area in ["read", "mapping"] {
        forbid_in_production(
            &format!("{usage}/{area}"),
            &[
                "usage::write::",
                "usage::counters::",
                "super::write::",
                "super::counters::",
                "SqlxUsageWriteRepository",
            ],
        );
    }
    forbid_in_production(
        &format!("{usage}/mapping"),
        &[
            "SqlxUsageReadRepository",
            "sqlx::query",
            "sqlx::QueryBuilder",
            "usage::read::",
            "super::read::",
        ],
    );
}
