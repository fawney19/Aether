use std::fs;
use std::path::{Path, PathBuf};

// 架构守卫在独立 integration test 中是顶层模块；helper 统一 pub(crate)，
// 子模块经 `use super::*` / `use super::{...}` 访问（与原 lib 内布局一致）。
pub(crate) fn collect_rust_files(root: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(root).unwrap_or_else(|error| panic!("{}: {error}", root.display())) {
        let entry = entry.expect("directory entry should be readable");
        let path = entry.path();
        if path.is_dir() {
            collect_rust_files(&path, files);
            continue;
        }
        if path.extension().and_then(|value| value.to_str()) == Some("rs") {
            files.push(path);
        }
    }
}

pub(crate) fn assert_no_sqlx_queries(root_relative_path: &str) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(root_relative_path);
    let mut files = Vec::new();
    collect_rust_files(&root, &mut files);

    let patterns = [
        "sqlx::query(",
        "sqlx::query_scalar",
        "sqlx::postgres::PgRow",
        "sqlx::Row",
        "PostgresPoolFactory",
        "PostgresPool",
        "query_scalar::<",
        "QueryBuilder<",
    ];
    let violations = files
        .into_iter()
        .filter_map(|path| {
            let source = fs::read_to_string(&path).expect("source file should be readable");
            let hits = patterns
                .iter()
                .filter(|pattern| source_contains_sql_pattern(&source, pattern))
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
        "disallowed SQL ownership violations:\n{}",
        violations.join("\n")
    );
}

fn source_contains_sql_pattern(source: &str, pattern: &str) -> bool {
    if pattern == "PostgresPool" {
        source
            .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
            .any(|identifier| identifier == pattern)
    } else {
        source.contains(pattern)
    }
}

#[test]
fn sql_pool_scan_distinguishes_pool_types_from_repository_names() {
    assert!(source_contains_sql_pattern(
        "pool: PostgresPool",
        "PostgresPool"
    ));
    assert!(source_contains_sql_pattern(
        "PostgresPool::connect(url)",
        "PostgresPool"
    ));
    assert!(!source_contains_sql_pattern(
        "PostgresPoolMemberScoreRepository::new(pool)",
        "PostgresPool"
    ));
}

pub(crate) fn assert_no_sensitive_log_patterns(root_relative_path: &str, patterns: &[&str]) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(root_relative_path);
    let mut files = Vec::new();
    collect_rust_files(&root, &mut files);

    let violations = files
        .into_iter()
        .filter_map(|path| {
            let source = fs::read_to_string(&path).expect("source file should be readable");
            let hits = patterns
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
        "disallowed sensitive logging patterns:\n{}",
        violations.join("\n")
    );
}

pub(crate) fn assert_no_module_dependency_patterns(root_relative_path: &str, patterns: &[&str]) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(root_relative_path);
    let mut files = Vec::new();
    collect_rust_files(&root, &mut files);

    let violations = files
        .into_iter()
        .filter_map(|path| {
            let source = fs::read_to_string(&path).expect("source file should be readable");
            let hits = patterns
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
        "disallowed module dependency patterns:\n{}",
        violations.join("\n")
    );
}

pub(crate) fn workspace_file_exists(root_relative_path: &str) -> bool {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(root_relative_path)
        .exists()
}

pub(crate) fn workspace_files_with_extension(
    root_relative_path: &str,
    extension: &str,
) -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(root_relative_path);
    let mut files = fs::read_dir(root)
        .expect("workspace directory should be readable")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some(extension))
        .collect::<Vec<_>>();
    files.sort();
    files
}

pub(crate) fn collect_workspace_rust_files(root_relative_path: &str) -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(root_relative_path);
    let mut files = Vec::new();
    collect_rust_files(&root, &mut files);
    files.sort();
    files
}

pub(crate) fn read_workspace_file(path: &str) -> String {
    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root should resolve");
    fs::read_to_string(workspace_root.join(path))
        .unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
}

pub(crate) fn read_workspace_module_tree(path: &str) -> String {
    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root should resolve");
    let root_path = workspace_root.join(path);
    let mut contents =
        vec![fs::read_to_string(&root_path).expect("source file should be readable")];

    let module_dir = if root_path.file_name().and_then(|value| value.to_str()) == Some("mod.rs") {
        root_path
            .parent()
            .expect("mod.rs should have parent module directory")
            .to_path_buf()
    } else if root_path.extension().and_then(|value| value.to_str()) == Some("rs") {
        root_path.with_extension("")
    } else {
        root_path.clone()
    };
    if module_dir.is_dir() {
        let mut files = Vec::new();
        collect_rust_files(&module_dir, &mut files);
        files.sort();
        for file in files {
            contents.push(fs::read_to_string(file).expect("source file should be readable"));
        }
    }

    contents.join("\n")
}

pub(crate) fn is_test_path(path: &Path) -> bool {
    let stem = path
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    path.components().any(|part| part.as_os_str() == "tests")
        || stem == "tests"
        || stem.ends_with("_tests")
}

pub(crate) fn read_gateway_production_module(relative: &str) -> String {
    let root = format!("apps/aether-gateway/src/{relative}");
    let files = collect_workspace_rust_files(&root);
    let parts = files
        .into_iter()
        .filter(|path| !is_test_path(path))
        .map(|path| {
            fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
        })
        .collect::<Vec<_>>();
    assert!(!parts.is_empty(), "empty module directory {root}");
    parts.join("\n")
}

mod admin_billing;
mod admin_model;
mod admin_observability;
mod admin_provider;
mod admin_shared;
mod admin_system;
mod admin_users;
mod ai_serving;
mod layout;
mod runtime_and_security;
mod sql_and_data;
mod usage;
mod workspace_tiers;
