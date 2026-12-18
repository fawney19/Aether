use super::{collect_workspace_rust_files, read_workspace_file, workspace_file_exists};

fn assert_manifest_excludes(manifest_path: &str, forbidden: &[&str]) {
    let manifest = read_workspace_file(manifest_path);
    let violations = forbidden
        .iter()
        .filter(|dependency| manifest.contains(**dependency))
        .copied()
        .collect::<Vec<_>>();
    assert!(
        violations.is_empty(),
        "{manifest_path} crosses its dependency tier through: {}",
        violations.join(", ")
    );
}

#[test]
fn pure_policy_crates_do_not_depend_on_runtime_adapters() {
    let pure_manifests = [
        "crates/aether-admission/Cargo.toml",
        "crates/aether-identity/Cargo.toml",
        "crates/aether-provider/quota/Cargo.toml",
        "crates/aether-money/Cargo.toml",
        "crates/aether-scheduling/contracts/Cargo.toml",
        "crates/aether-billing/contracts/Cargo.toml",
        "crates/aether-usage/metering/Cargo.toml",
        "crates/aether-analytics/Cargo.toml",
        "crates/aether-billing/pricing/Cargo.toml",
        "crates/aether-wallet/Cargo.toml",
        "crates/aether-provider/catalog/Cargo.toml",
        "crates/aether-task/contracts/Cargo.toml",
        "crates/aether-usage/contracts/Cargo.toml",
    ];
    let forbidden = [
        "axum",
        "sqlx",
        "redis",
        "reqwest",
        "wreq",
        "tokio",
        "aether-data-runtime",
        "aether-gateway",
    ];

    for manifest in pure_manifests {
        assert_manifest_excludes(manifest, &forbidden);
    }
}

#[test]
fn pricing_wallet_and_admission_rules_keep_independent_dependency_graphs() {
    for path in [
        "crates/aether-wallet/Cargo.toml",
        "crates/aether-admission/Cargo.toml",
        "crates/aether-analytics/Cargo.toml",
    ] {
        let manifest = read_workspace_file(path);
        assert!(manifest.contains("aether-money.workspace = true"));
        assert_manifest_excludes(
            path,
            &[
                "aether-data-",
                "aether-billing.workspace",
                "aether-billing-pricing",
                "aether-usage-runtime",
                "aether-scheduling-selection",
                "aether-scheduling-pool",
                "aether-ai-serving",
            ],
        );
    }
    assert_manifest_excludes(
        "crates/aether-billing/pricing/Cargo.toml",
        &[
            "aether-wallet",
            "aether-data-",
            "aether-admission",
            "aether-analytics",
            "aether-usage-",
            "aether-scheduling-pool",
            "aether-scheduling-selection",
        ],
    );
    for directory in ["identity", "dispatch/pool_scheduler"] {
        let root = format!("apps/aether-gateway/src/{directory}");
        for path in collect_workspace_rust_files(&root) {
            let source = std::fs::read_to_string(&path).unwrap();
            for forbidden in [
                "aether_billing::",
                "aether_billing_pricing::",
                "reserve_usage_policy_cost(",
                "allocate_quota(",
            ] {
                assert!(
                    !source.contains(forbidden),
                    "{} should not own charge calculation or allocation ({forbidden})",
                    path.display()
                );
            }
        }
    }
    super::assert_no_sqlx_queries("src/admission");
    super::assert_no_sqlx_queries("src/wallet");
}

#[test]
fn database_adapters_are_independent_driver_boundaries() {
    let path = "crates/aether-data/adapters/postgres/Cargo.toml";
    let manifest = read_workspace_file(path);
    assert!(manifest.contains("aether-data-contracts.workspace = true"));
    assert!(manifest.contains("features = [\"postgres\""));
    assert_manifest_excludes(path, &["aether-gateway", "axum"]);
}

#[test]
fn data_facade_preserves_legacy_driver_paths_without_owning_driver_code() {
    let source = read_workspace_file("crates/aether-data/runtime/src/driver/postgres.rs");
    assert!(source.contains("pub use aether_data_adapters_postgres::*;"));
    assert!(!source.contains("sqlx::"));
}

#[test]
fn gateway_runtime_components_keep_focused_dependency_surfaces() {
    assert_manifest_excludes(
        "crates/aether-gateway/frontdoor/Cargo.toml",
        &[
            "aether-data",
            "aether-provider-transport",
            "aether-gateway-workers",
            "sqlx",
            "redis",
        ],
    );
    assert_manifest_excludes(
        "crates/aether-gateway/workers/Cargo.toml",
        &[
            "axum",
            "aether-gateway-frontdoor",
            "aether-provider-transport",
        ],
    );
    assert_manifest_excludes(
        "crates/aether-gateway/execution/Cargo.toml",
        &[
            "axum",
            "sqlx",
            "redis",
            "aether-data",
            "aether-gateway-frontdoor",
            "aether-gateway-workers",
        ],
    );
    assert_manifest_excludes(
        "crates/aether-gateway/control/Cargo.toml",
        &[
            "sqlx",
            "redis",
            "reqwest",
            "aether-data",
            "aether-provider-transport",
            "aether-gateway-workers",
        ],
    );
    assert_manifest_excludes(
        "crates/aether-gateway/tunnel/Cargo.toml",
        &[
            "axum",
            "sqlx",
            "redis",
            "reqwest",
            "wreq",
            "aether-data",
            "aether-provider-transport",
            "aether-gateway-workers",
        ],
    );
    assert_manifest_excludes(
        "crates/aether-testing/loadtools/Cargo.toml",
        &[
            "aether-gateway",
            "aether-testing-harness",
            "aether-data",
            "axum",
            "redis",
        ],
    );
}

#[test]
fn tunnel_binary_uses_shared_tunnel_boundary_without_gateway_runtime_dependency() {
    let manifest = read_workspace_file("apps/aether-tunnel/Cargo.toml");
    let dependencies = manifest
        .split_once("[dependencies]")
        .expect("tunnel manifest should declare dependencies")
        .1
        .split("[dev-dependencies]")
        .next()
        .expect("normal dependency section should exist");

    assert!(dependencies.contains("aether-gateway-tunnel.workspace = true"));
    assert!(!dependencies.contains("aether-gateway.workspace = true"));

    let protocol_facade = read_workspace_file("apps/aether-tunnel/src/tunnel/protocol.rs");
    assert!(protocol_facade.contains("aether_gateway_tunnel::protocol::*"));
}

#[test]
fn data_facade_defaults_to_postgres_and_gateway_selects_all_drivers_explicitly() {
    let data_manifest = read_workspace_file("crates/aether-data/runtime/Cargo.toml");
    assert!(data_manifest.contains("default = [\"postgres\"]"));
    assert!(data_manifest
        .contains("aether-data-adapters-postgres = { workspace = true, optional = true }"));
    assert!(data_manifest
        .contains("postgres = [\"dep:aether-data-adapters-postgres\", \"sqlx/postgres\"]"));
    assert!(data_manifest.contains("all-drivers = [\"postgres\"]"));

    let gateway_manifest = read_workspace_file("apps/aether-gateway/Cargo.toml");
    assert!(gateway_manifest
        .contains("aether-data-runtime = { workspace = true, features = [\"all-drivers\"] }"));

    let data_lib = read_workspace_file("crates/aether-data/runtime/src/lib.rs");
    assert!(data_lib.contains("pub use backend::PostgresBackend;"));
}

#[test]
fn data_query_helpers_belong_to_adapters_not_the_runtime_facade() {
    let data_manifest = read_workspace_file("crates/aether-data/runtime/Cargo.toml");
    assert!(
        !data_manifest.contains("aether-data-query.workspace = true"),
        "aether-data-runtime should not keep a direct query-helper dependency after SQL repositories move to adapters"
    );

    let manifest = read_workspace_file("crates/aether-data/adapters/postgres/Cargo.toml");
    assert!(manifest.contains("aether-data-query.workspace = true"));

    let query_helpers = read_workspace_file("crates/aether-data/query/src/lib.rs");
    assert!(query_helpers.contains("Postgres"));
}

#[test]
fn gateway_tunnel_protocol_path_is_a_thin_compatibility_facade() {
    let source =
        read_workspace_file("apps/aether-gateway/src/infrastructure/tunnel/embedded/protocol.rs");
    assert_eq!(
        source.trim(),
        "pub use aether_gateway_tunnel::embedded::protocol::*;"
    );
}

#[test]
fn frontdoor_owns_bounded_request_body_buffering() {
    let frontdoor = read_workspace_file("crates/aether-gateway/frontdoor/src/body.rs");
    assert!(frontdoor.contains("acquire_many_owned"));
    assert!(frontdoor.contains("body.into_data_stream()"));
    assert!(frontdoor.contains("try_reserve_bytes"));
    assert!(frontdoor.contains("BodyBufferReservation"));

    let gateway = read_workspace_file("apps/aether-gateway/src/api/handlers/proxy/body_buffer.rs");
    assert!(gateway.contains("FrontdoorBodyBufferPolicy"));
    assert!(!gateway.contains("acquire_many_owned"));
    assert!(!gateway.contains("request_body_collection_exceeded_limit"));
}

#[test]
fn benchmark_binaries_are_outside_the_reusable_testkit() {
    let testkit_bin = "crates/aether-testing/harness/src/bin";
    assert!(
        !workspace_file_exists(testkit_bin) || collect_workspace_rust_files(testkit_bin).is_empty(),
        "aether-testing-harness must not own benchmark binaries"
    );
    assert!(
        !collect_workspace_rust_files("crates/aether-testing/loadtools/src/bin").is_empty(),
        "standalone load tools should live in aether-testing-loadtools"
    );
    assert!(
        !collect_workspace_rust_files("crates/aether-testing/integration/src/bin").is_empty(),
        "gateway-backed scenarios should live in aether-testing-integration"
    );
}

#[test]
fn testkit_gateway_harness_is_opt_in() {
    let testkit_manifest = read_workspace_file("crates/aether-testing/harness/Cargo.toml");
    assert!(
        testkit_manifest.contains("default = []"),
        "aether-testing-harness should keep the default feature set dependency-light"
    );
    assert!(
        testkit_manifest
            .contains("gateway = [\"dep:aether-gateway\", \"dep:aether-runtime-state\"]"),
        "gateway harnesses should be behind the explicit gateway feature"
    );
    assert!(
        testkit_manifest.contains("postgres = [\"dep:aether-data-runtime\", \"dep:sqlx\"]"),
        "Postgres schema helpers should be behind the explicit postgres feature"
    );
    assert!(testkit_manifest.contains(
        "aether-gateway = { workspace = true, features = [\"testkit\"], optional = true }"
    ));

    let testkit_lib =
        read_workspace_file("crates/aether-testing/harness/src/lib.rs").replace("\r\n", "\n");
    for module in ["execution_runtime", "gateway", "tunnel"] {
        assert!(
            testkit_lib.contains(&format!("#[cfg(feature = \"gateway\")]\nmod {module};")),
            "aether-testing-harness::{module} should be feature-gated"
        );
    }
    assert!(
        testkit_lib.contains("#[cfg(feature = \"postgres\")]\nmod postgres;"),
        "the Postgres helper should be feature-gated"
    );

    let integration_manifest = read_workspace_file("crates/aether-testing/integration/Cargo.toml");
    assert!(integration_manifest.contains(
        "aether-testing-harness = { workspace = true, features = [\"gateway\", \"postgres\"] }"
    ));
}
