//! Resolve modules from actual Cargo targets, including CLI entry points,
//! examples, integration tests, build scripts and feature-gated modules.

use super::syntax::{inspect, lower_case};
use super::{collect_rust_files, fs, BTreeSet, Path, PathBuf};
use serde::Deserialize;
use std::process::Command;

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    workspace_root: PathBuf,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    manifest_path: PathBuf,
    targets: Vec<Target>,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
    kind: Option<String>,
}

#[derive(Deserialize)]
struct Target {
    name: String,
    kind: Vec<String>,
    src_path: PathBuf,
}

fn workspace() -> Metadata {
    let output = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--locked",
            "--offline",
        ])
        .output()
        .expect("run cargo metadata");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("Cargo workspace metadata")
}

#[test]
fn package_names_and_library_imports_follow_workspace_conventions() {
    let metadata = workspace();
    assert!(!metadata.packages.is_empty());
    for package in metadata.packages {
        let name = &package.name;
        assert!(
            name.starts_with("aether-") && lower_case(name, '-'),
            "{name}"
        );
        let directory = package.manifest_path.parent().unwrap();
        let path = directory.strip_prefix(&metadata.workspace_root).unwrap();
        let mut parts = path.iter().map(|part| part.to_str().unwrap());
        assert!(matches!(parts.next(), Some("apps" | "crates")), "{name}");
        assert_eq!(
            *name,
            parts.collect::<Vec<_>>().join("-"),
            "{}",
            path.display()
        );
        assert!(
            !name.split('-').any(|segment| segment == "core"),
            "{name} needs a domain-specific name"
        );
        for part in path {
            assert!(
                lower_case(part.to_str().unwrap(), '-'),
                "{}",
                directory.display()
            );
        }
        for target in &package.targets {
            if target.kind.iter().any(|kind| kind == "lib") {
                assert_eq!(target.name, name.replace('-', "_"), "library of {name}");
            }
        }
    }
}

impl Metadata {
    fn package(&self, name: &str) -> &Package {
        self.packages
            .iter()
            .find(|package| package.name == name)
            .unwrap_or_else(|| panic!("missing workspace package {name}"))
    }

    // Follow declared normal edges, including optional and renamed packages.
    // Cargo --no-deps lists third-party crates at the workspace boundary.
    fn normal_dependencies(&self, name: &str) -> BTreeSet<&str> {
        let mut pending = vec![self.package(name)];
        let mut dependencies = BTreeSet::new();
        while let Some(package) = pending.pop() {
            for dep in &package.dependencies {
                if dep.kind.is_some() || !dependencies.insert(dep.name.as_str()) {
                    continue;
                }
                if let Some(next) = self.packages.iter().find(|p| p.name == dep.name) {
                    pending.push(next);
                }
            }
        }
        dependencies
    }

    fn exclude(&self, name: &str, forbidden: &[&str]) {
        let dependencies = self.normal_dependencies(name);
        for dependency in forbidden {
            assert!(
                !dependencies.contains(dependency),
                "{name} pulls in {dependency}"
            );
        }
    }
}

#[test]
fn scheduling_is_independent_of_charging_and_repository_implementations() {
    let metadata = workspace();
    for package in [
        "aether-scheduling-contracts",
        "aether-scheduling-selection",
        "aether-scheduling-routing",
        "aether-scheduling-pool",
        "aether-scheduling-dispatch",
        "aether-scheduling-runtime",
        "aether-provider-quota",
        "aether-identity",
        "aether-provider-catalog",
        "aether-ai-serving",
        "aether-video-tasks",
        "aether-video-tasks-contracts",
    ] {
        metadata.exclude(
            package,
            &[
                "aether-wallet",
                "aether-billing",
                "aether-billing-pricing",
                "aether-usage-runtime",
                "aether-usage-contracts",
                "aether-data-contracts",
                "aether-data-runtime",
                "aether-gateway",
                "sqlx",
            ],
        );
        if package != "aether-scheduling-runtime" {
            metadata.exclude(package, &["aether-runtime-state", "tokio", "redis", "axum"]);
        }
    }
    metadata.exclude(
        "aether-wallet",
        &["aether-provider-quota", "aether-scheduling-runtime"],
    );
    assert!(metadata
        .normal_dependencies("aether-scheduling-selection")
        .contains("aether-provider-quota"));
}

#[test]
fn provider_adapters_do_not_pull_in_wallet_or_queue_implementations() {
    let metadata = workspace();
    metadata.exclude(
        "aether-provider-models",
        &["aether-scheduling-selection", "aether-scheduling-runtime"],
    );
    for package in [
        "aether-provider-pool",
        "aether-provider-transport",
        "aether-provider-models",
    ] {
        metadata.exclude(
            package,
            &[
                "aether-data-contracts",
                "aether-data-runtime",
                "aether-wallet",
                "aether-billing",
                "aether-usage-runtime",
                "aether-gateway",
                "sqlx",
            ],
        );
    }
}

#[test]
fn charging_shares_event_and_metering_contracts_without_owning_queue_io() {
    let metadata = workspace();
    for rule in [
        "aether-usage-contracts",
        "aether-billing",
        "aether-usage-metering",
    ] {
        metadata.exclude(
            rule,
            &[
                "aether-analytics",
                "aether-wallet",
                "aether-scheduling-pool",
            ],
        );
    }
    for package in [
        "aether-usage-contracts",
        "aether-usage-metering",
        "aether-billing",
        "aether-billing-pricing",
        "aether-billing-contracts",
        "aether-money",
        "aether-wallet",
    ] {
        metadata.exclude(
            package,
            &[
                "aether-usage-runtime",
                "aether-data-contracts",
                "aether-data-runtime",
                "aether-runtime-state",
                "aether-gateway",
                "aether-scheduling-runtime",
                "aether-scheduling-selection",
                "tokio",
                "sqlx",
                "redis",
                "axum",
                "reqwest",
                "wreq",
            ],
        );
    }
    for consumer in ["aether-billing", "aether-usage-runtime"] {
        for contract in ["aether-usage-contracts", "aether-usage-metering"] {
            assert!(
                metadata
                    .package(consumer)
                    .dependencies
                    .iter()
                    .any(|d| { d.kind.is_none() && d.name == contract }),
                "{consumer} should consume {contract} directly"
            );
        }
    }
    metadata.exclude(
        "aether-billing",
        &["aether-wallet", "aether-provider-quota"],
    );
}

fn package_files(root: &Path) -> BTreeSet<PathBuf> {
    let mut files = Vec::new();
    for name in ["src", "examples", "tests", "benches"] {
        let dir = root.join(name);
        if dir.is_dir() {
            collect_rust_files(&dir, &mut files);
        }
    }
    // Do not traverse build artifacts or nested workspace members.
    for entry in fs::read_dir(root).unwrap() {
        let file = entry.unwrap().path();
        if file.extension().is_some_and(|ext| ext == "rs") && file.is_file() {
            files.push(file);
        }
    }
    files.into_iter().collect()
}

fn resolve_child(base: &Path, files: &BTreeSet<PathBuf>) -> Result<PathBuf, String> {
    let flat = base.with_extension("rs");
    let nested = base.join("mod.rs");
    match (files.contains(&flat), files.contains(&nested)) {
        (true, false) => Ok(flat),
        (false, true) => Ok(nested),
        (true, true) => Err(format!("ambiguous module {}", base.display())),
        (false, false) => Err(format!("missing module {}", base.display())),
    }
}

fn check_package(package: &Package, errors: &mut Vec<String>) {
    let root = package.manifest_path.parent().unwrap();
    let files = package_files(root);
    let mut visited = BTreeSet::new();
    let mut pending = Vec::new();
    for target in &package.targets {
        let path = &target.src_path;
        pending.push((path.clone(), path.parent().unwrap().to_path_buf()));
    }
    while let Some((path, base)) = pending.pop() {
        // Several binaries may share a support module.
        if !visited.insert(path.clone()) {
            continue;
        }
        let relative = path.strip_prefix(root).unwrap();
        let stem = path.file_stem().unwrap().to_str().unwrap();
        let cli = package
            .targets
            .iter()
            .any(|target| target.src_path == path && target.kind.iter().any(|kind| kind == "bin"));
        let valid_name = lower_case(stem, '_') || (cli && lower_case(stem, '-'));
        if !valid_name
            || stem.split(['_', '-']).any(|part| part == "core")
            || relative.parent().unwrap().iter().any(|part| {
                let name = part.to_str().unwrap();
                name.split('_').any(|segment| segment == "core") || !lower_case(name, '_')
            })
        {
            errors.push(format!("nonstandard Rust path {}", path.display()));
        }
        let source =
            fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let source = inspect(&source).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        for error in source.errors {
            errors.push(format!("{}: {error}", path.display()));
        }
        for child in source.children {
            let module = base.join(child);
            match resolve_child(&module, &files) {
                Ok(file) => pending.push((file, module)),
                Err(error) => errors.push(format!("{}: {error}", path.display())),
            }
        }
    }
    for path in files.difference(&visited) {
        errors.push(format!("unreachable Rust source {}", path.display()));
    }
}

#[test]
fn all_workspace_targets_use_standard_module_paths() {
    let mut errors = Vec::new();
    for package in workspace().packages {
        check_package(&package, &mut errors);
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn only_modules_reachable_from_a_cargo_target_count_as_attached() {
    let root = std::env::temp_dir().join(format!("aether-layout-{}", uuid::Uuid::new_v4()));
    let src = root.join("src");
    fs::create_dir_all(src.join("orphan")).unwrap();
    fs::create_dir_all(src.join("bin/support")).unwrap();
    fs::write(src.join("lib.rs"), "").unwrap();
    fs::write(src.join("orphan.rs"), "mod child;").unwrap();
    fs::write(src.join("orphan/child.rs"), "").unwrap();
    fs::write(src.join("bin/support/mod.rs"), "").unwrap();
    let mut targets = vec![Target {
        name: "aether_example".into(),
        kind: vec!["lib".into()],
        src_path: src.join("lib.rs"),
    }];
    for name in ["aether-one", "aether-two"] {
        let src_path = src.join(format!("bin/{name}.rs"));
        fs::write(&src_path, "mod support; fn main() {}").unwrap();
        targets.push(Target {
            name: name.into(),
            kind: vec!["bin".into()],
            src_path,
        });
    }
    let package = Package {
        name: "aether-example".into(),
        manifest_path: root.join("Cargo.toml"),
        targets,
        dependencies: Vec::new(),
    };
    let mut detached = Vec::new();
    check_package(&package, &mut detached);
    fs::write(src.join("lib.rs"), "mod orphan;").unwrap();
    let mut attached = Vec::new();
    check_package(&package, &mut attached);
    fs::remove_dir_all(&root).unwrap();

    assert_eq!(detached.len(), 2, "{detached:?}");
    for file in ["orphan.rs", "orphan/child.rs"] {
        assert!(detached.contains(&format!(
            "unreachable Rust source {}",
            src.join(file).display()
        )));
    }
    assert!(attached.is_empty(), "{attached:?}");
}

#[test]
fn either_module_layout_is_valid_but_both_are_ambiguous() {
    let module = Path::new("pool/scheduler");
    let mut files = BTreeSet::new();
    assert!(resolve_child(module, &files)
        .unwrap_err()
        .contains("missing"));
    let nested = module.join("mod.rs");
    let flat = module.with_extension("rs");
    files.insert(nested.clone());
    assert_eq!(resolve_child(module, &files).unwrap(), nested);
    files.insert(flat.clone());
    assert!(resolve_child(module, &files)
        .unwrap_err()
        .contains("ambiguous"));
    files.remove(&nested);
    assert_eq!(resolve_child(module, &files).unwrap(), flat);
}
