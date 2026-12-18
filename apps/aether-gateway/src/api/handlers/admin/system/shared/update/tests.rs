use super::*;
use flate2::Compression;

fn temp_test_dir(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock should be after epoch")
        .as_nanos();
    std::env::temp_dir().join(format!(
        "aether-update-{name}-{}-{nanos}",
        std::process::id()
    ))
}

fn write_release_payload(root: &Path) {
    std::fs::create_dir_all(root.join("bin")).expect("bin dir should be created");
    std::fs::create_dir_all(root.join("frontend")).expect("frontend dir should be created");
    std::fs::write(root.join("bin/aether-gateway"), b"test-binary")
        .expect("binary should be written");
    std::fs::write(root.join("frontend/index.html"), b"<html></html>")
        .expect("frontend index should be written");
}

#[test]
fn reading_update_history_rewrites_legacy_sensitive_fields() {
    let dir = temp_test_dir("history-read-redaction");
    let path = dir.join(UPDATE_HISTORY_FILENAME);
    std::fs::create_dir_all(&dir).expect("history directory should be created");
    let legacy = json!([{
        "timestamp": "Bearer timestamp-secret",
        "operation": "prepare?token=operation-secret",
        "success": false,
        "error": "download failed for https://user:password@internal.test/file?token=query-secret; Authorization: Bearer error-secret",
        "output_tail": "installed /opt/private; access_token=output-secret"
    }]);
    std::fs::write(
        &path,
        serde_json::to_vec_pretty(&legacy).expect("legacy history should serialize"),
    )
    .expect("legacy history should be written");

    let entries = read_update_history_at_path(&path);

    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].timestamp, "1970-01-01T00:00:00Z");
    assert_eq!(entries[0].operation, "unknown");
    assert_eq!(
        entries[0].error.as_deref(),
        Some("Update package download failed")
    );
    assert_eq!(
        entries[0].output_tail.as_deref(),
        Some("System update step completed")
    );

    let persisted = std::fs::read_to_string(&path).expect("history should remain readable");
    for secret in [
        "timestamp-secret",
        "operation-secret",
        "user:password",
        "query-secret",
        "error-secret",
        "/opt/private",
        "output-secret",
    ] {
        assert!(
            !persisted.contains(secret),
            "persisted history leaked {secret}"
        );
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn appending_update_history_sanitizes_existing_entries_before_write() {
    let dir = temp_test_dir("history-append-redaction");
    let path = dir.join(UPDATE_HISTORY_FILENAME);
    std::fs::create_dir_all(&dir).expect("history directory should be created");
    let legacy = json!([{
        "timestamp": "2026-08-27T00:00:00Z",
        "operation": "apply",
        "success": false,
        "error": "Authorization: Bearer legacy-secret",
        "output_tail": "legacy output token=old-secret"
    }]);
    std::fs::write(
        &path,
        serde_json::to_vec_pretty(&legacy).expect("legacy history should serialize"),
    )
    .expect("legacy history should be written");

    append_update_history_at_path(
        &path,
        "rollback",
        false,
        Some("failed with Bearer new-secret"),
        Some("private output new-output-secret"),
    );

    let persisted = std::fs::read_to_string(&path).expect("history should remain readable");
    assert!(!persisted.contains("legacy-secret"));
    assert!(!persisted.contains("old-secret"));
    assert!(!persisted.contains("new-secret"));
    assert!(!persisted.contains("new-output-secret"));
    let entries: Vec<UpdateHistoryEntry> =
        serde_json::from_str(&persisted).expect("sanitized history should parse");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].error.as_deref(), Some("System update failed"));
    assert_eq!(
        entries[1].output_tail.as_deref(),
        Some("System rollback applied")
    );
    std::fs::remove_dir_all(dir).ok();
}

#[cfg(unix)]
#[test]
fn update_metadata_atomic_write_is_private_and_rejects_symlink_destination() {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let dir = temp_test_dir("metadata-atomic");
    std::fs::create_dir_all(&dir).expect("metadata directory should be created");
    let path = dir.join(UPDATE_HISTORY_FILENAME);

    write_update_metadata_atomic(&path, b"first").expect("metadata should be written");
    write_update_metadata_atomic(&path, b"second").expect("metadata should be replaced");
    assert_eq!(std::fs::read(&path).unwrap(), b"second");
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o077,
        0,
        "update metadata must remain private"
    );

    std::fs::remove_file(&path).unwrap();
    let victim = dir.join("victim");
    std::fs::write(&victim, b"known-good").unwrap();
    symlink(&victim, &path).expect("metadata symlink should be created");

    let err = write_update_metadata_atomic(&path, b"attacker-controlled")
        .expect_err("symlink destination must be rejected");

    assert!(err.contains("安全的普通文件"));
    assert!(remove_update_metadata_file(&path).is_err());
    assert_eq!(std::fs::read(&victim).unwrap(), b"known-good");
    assert!(
        std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink(),
        "rejected metadata symlink must not be followed or replaced"
    );
    assert!(
        std::fs::read_dir(&dir).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".aether-update-metadata-")
        }),
        "atomic write must not leave temporary files"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[cfg(unix)]
#[test]
fn update_history_does_not_read_or_rewrite_symlink_target() {
    use std::os::unix::fs::symlink;

    let dir = temp_test_dir("history-symlink");
    std::fs::create_dir_all(&dir).expect("history directory should be created");
    let victim = dir.join("victim.json");
    let victim_contents = br#"[{"timestamp":"2026-01-01T00:00:00Z","operation":"apply","success":true,"error":null,"output_tail":null}]"#;
    std::fs::write(&victim, victim_contents).unwrap();
    let path = dir.join(UPDATE_HISTORY_FILENAME);
    symlink(&victim, &path).expect("history symlink should be created");

    assert!(read_update_history_at_path(&path).is_empty());
    assert_eq!(std::fs::read(&victim).unwrap(), victim_contents);
    assert!(std::fs::symlink_metadata(&path)
        .unwrap()
        .file_type()
        .is_symlink());
    std::fs::remove_dir_all(dir).ok();
}

#[cfg(unix)]
#[test]
fn previous_release_metadata_is_atomic_and_rejects_symlink_input() {
    use std::os::unix::fs::symlink;

    let base = temp_test_dir("previous-release");
    let release = base.join("releases/v1.2.3");
    write_release_payload(&release);
    symlink(&release, base.join("current")).expect("current link should be created");

    save_previous_release_at(&base).expect("previous release should be persisted");
    assert_eq!(find_rollback_target_at(&base).as_deref(), Some("v1.2.3"));

    let previous = base.join(PREVIOUS_RELEASE_FILENAME);
    std::fs::remove_file(&previous).unwrap();
    let victim = base.join("victim");
    std::fs::write(&victim, b"v1.2.3").unwrap();
    symlink(&victim, &previous).expect("previous-release symlink should be created");

    assert!(find_rollback_target_at(&base).is_none());
    assert!(save_previous_release_at(&base).is_err());
    assert_eq!(std::fs::read(&victim).unwrap(), b"v1.2.3");
    std::fs::remove_dir_all(base).ok();
}

#[cfg(unix)]
#[test]
fn previous_release_rejects_current_link_outside_managed_releases() {
    use std::os::unix::fs::symlink;

    let base = temp_test_dir("outside-current");
    std::fs::create_dir_all(base.join("releases")).unwrap();
    let outside = temp_test_dir("outside-current-target");
    write_release_payload(&outside);
    symlink(&outside, base.join("current")).expect("outside current link should be created");

    assert!(current_release_name_at(&base).is_none());
    assert!(save_previous_release_at(&base).is_err());
    assert!(!base.join(PREVIOUS_RELEASE_FILENAME).exists());
    std::fs::remove_dir_all(base).ok();
    std::fs::remove_dir_all(outside).ok();
}

#[test]
fn update_strategy_defaults_to_self_only_for_release_builds() {
    assert_eq!(
        UpdateStrategy::from_env_value(None, true),
        UpdateStrategy::SelfManaged
    );
    assert_eq!(
        UpdateStrategy::from_env_value(None, false),
        UpdateStrategy::Manual
    );
}

#[test]
fn update_strategy_parses_docker_as_non_self_update() {
    assert_eq!(
        UpdateStrategy::from_env_value(Some("docker"), true),
        UpdateStrategy::Docker
    );
    assert_eq!(
        UpdateStrategy::from_env_value(Some("compose"), true),
        UpdateStrategy::Docker
    );
    assert_eq!(
        UpdateStrategy::from_env_value(Some("unknown"), true),
        UpdateStrategy::Manual
    );
}

#[test]
fn deployment_topology_defaults_to_single_node() {
    assert_eq!(
        DeploymentTopology::from_env_value(None),
        DeploymentTopology::SingleNode
    );
    assert_eq!(
        DeploymentTopology::from_env_value(Some("multi-node")),
        DeploymentTopology::MultiNode
    );
}

#[test]
fn multi_node_topology_disables_self_update() {
    assert!(self_update_supported_for(
        true,
        UpdateStrategy::SelfManaged,
        DeploymentTopology::SingleNode,
    ));
    assert!(!self_update_supported_for(
        true,
        UpdateStrategy::SelfManaged,
        DeploymentTopology::MultiNode,
    ));
}

#[test]
fn update_capability_omits_internal_paths_and_dynamic_commands() {
    let payload = build_admin_system_update_capability_payload();

    for field in ["install_root", "base_dir", "data_dir", "logs_dir"] {
        assert!(payload.get(field).is_none(), "capability exposed {field}");
    }
    if let Some(command) = payload
        .get("docker_update_command")
        .and_then(serde_json::Value::as_str)
    {
        assert_eq!(command, "./update.sh");
    }
}

#[test]
fn update_finds_nested_release_payload_dir() {
    let staging = temp_test_dir("nested");
    let bundle = staging.join("aether-v1.2.3-linux-amd64");
    write_release_payload(&bundle);

    let found = find_release_payload_dir(&staging).expect("payload dir should be found");

    assert_eq!(found, bundle);
    std::fs::remove_dir_all(staging).ok();
}

#[test]
fn update_rejects_nested_payload_with_extra_top_level_entries() {
    let staging = temp_test_dir("nested-extra");
    let bundle = staging.join("aether-v1.2.3-linux-amd64");
    write_release_payload(&bundle);
    std::fs::write(staging.join("unexpected"), b"extra").expect("extra entry should be written");

    let err =
        find_release_payload_dir(&staging).expect_err("extra top-level entries must be rejected");

    assert!(err.contains("一个顶层版本目录"));
    std::fs::remove_dir_all(staging).ok();
}

#[cfg(unix)]
#[test]
fn update_revalidates_release_tree_before_activation() {
    use std::os::unix::fs::symlink;

    let release = temp_test_dir("payload-revalidation");
    write_release_payload(&release);
    let victim = release.join("victim");
    std::fs::write(&victim, b"outside-index").unwrap();
    std::fs::remove_file(release.join("frontend/index.html")).unwrap();
    symlink(&victim, release.join("frontend/index.html")).unwrap();

    let err = validate_release_payload_dir(&release)
        .expect_err("post-extraction symlink must be rejected");
    assert!(err.contains("符号链接"));

    std::fs::remove_file(release.join("frontend/index.html")).unwrap();
    std::fs::hard_link(&victim, release.join("frontend/index.html")).unwrap();
    let err = validate_release_payload_dir(&release)
        .expect_err("post-extraction hard link must be rejected");
    assert!(err.contains("硬链接"));
    std::fs::remove_dir_all(release).ok();
}

#[cfg(unix)]
#[test]
fn update_switch_uses_unique_relative_symlink_without_deleting_predictable_paths() {
    use std::os::unix::fs::symlink;

    let base = temp_test_dir("atomic-current-switch");
    write_release_payload(&base.join("releases/v1.0.0"));
    write_release_payload(&base.join("releases/v2.0.0"));
    symlink("releases/v1.0.0", base.join("current")).unwrap();
    let predictable = base.join("current.new");
    std::fs::create_dir(&predictable).unwrap();
    std::fs::write(predictable.join("keep"), b"known-good").unwrap();

    switch_current_symlink_at(&base, "v2.0.0").expect("version switch should succeed");

    assert_eq!(
        std::fs::read_link(base.join("current")).unwrap(),
        PathBuf::from("releases/v2.0.0")
    );
    assert_eq!(
        std::fs::read(predictable.join("keep")).unwrap(),
        b"known-good"
    );
    assert!(std::fs::read_dir(&base).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".current-")
    }));
    std::fs::remove_dir_all(base).ok();
}

#[test]
fn update_finds_flat_release_payload_dir() {
    let staging = temp_test_dir("flat");
    write_release_payload(&staging);

    let found = find_release_payload_dir(&staging).expect("payload dir should be found");

    assert_eq!(found, staging);
    std::fs::remove_dir_all(found).ok();
}

#[test]
fn update_accepts_release_workflow_archive_layout() {
    let fixture = temp_test_dir("workflow-layout-source");
    let payload = fixture.join("payload");
    write_release_payload(&payload);
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), Compression::default());
    {
        let mut builder = tar::Builder::new(&mut encoder);
        builder
            .append_dir_all("aether-v1.2.3-linux-amd64", &payload)
            .expect("workflow-style bundle should be appended");
        builder.finish().expect("tar builder should finish");
    }
    let tarball = encoder.finish().expect("gzip encoder should finish");
    let staging = temp_test_dir("workflow-layout-destination");
    std::fs::create_dir_all(&staging).expect("staging should be created");

    unpack_release_archive(&tarball, &staging)
        .expect("workflow-style release archive should unpack");
    let found =
        find_release_payload_dir(&staging).expect("workflow-style release payload should be found");
    validate_release_payload_dir(&found).expect("workflow-style release payload should validate");

    assert_eq!(
        found.file_name().and_then(|name| name.to_str()),
        Some("aether-v1.2.3-linux-amd64")
    );
    std::fs::remove_dir_all(fixture).ok();
    std::fs::remove_dir_all(staging).ok();
}

#[test]
fn update_rejects_unsafe_release_names() {
    assert!(safe_release_name("v1.2.3").is_ok());
    assert!(safe_release_name("../v1.2.3").is_err());
    assert!(safe_release_name("v1.2.3/linux").is_err());
    assert!(safe_release_name("").is_err());
}

#[test]
fn update_validates_download_urls() {
    assert!(validate_update_download_url(
        "https://github.com/fawney19/Aether/releases/download/v1/aether.tar.gz"
    )
    .is_ok());
    assert!(validate_update_download_url(
        "https://objects.githubusercontent.com/github-production-release-asset/test"
    )
    .is_ok());
    assert!(validate_update_download_url(
        "https://release-assets.githubusercontent.com/github-production-release-asset/test"
    )
    .is_ok());
    assert!(validate_update_download_url(
        "http://github.com/fawney19/Aether/releases/download/v1/aether.tar.gz"
    )
    .is_err());
    assert!(validate_update_download_url(
        "https://user@github.com/fawney19/Aether/releases/download/v1/aether.tar.gz"
    )
    .is_err());
    assert!(validate_update_download_url("https://github.com.evil.test/aether.tar.gz").is_err());
    assert!(validate_update_download_url("https://example.com/aether.tar.gz").is_err());
}

#[test]
fn update_binds_tarball_and_checksum_to_official_same_version_release() {
    let platform = if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    };
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "amd64"
    };
    let tarball = format!(
            "https://github.com/fawney19/Aether/releases/download/v1.2.3/aether-v1.2.3-{platform}-{arch}.tar.gz"
        );
    let checksums = "https://github.com/fawney19/Aether/releases/download/v1.2.3/SHA256SUMS";

    validate_update_release_urls("v1.2.3", &tarball, checksums)
        .expect("matching official release assets should pass");

    for (bad_tarball, bad_checksums) in [
        (
            tarball.replace("fawney19/Aether", "attacker/project"),
            checksums.to_string(),
        ),
        (tarball.clone(), checksums.replace("/v1.2.3/", "/v1.2.2/")),
        (
            tarball.replace(&format!("-{arch}.tar.gz"), "-wrong.tar.gz"),
            checksums.to_string(),
        ),
        (format!("{tarball}?token=unexpected"), checksums.to_string()),
    ] {
        assert!(
            validate_update_release_urls("v1.2.3", &bad_tarball, &bad_checksums).is_err(),
            "mismatched update assets must be rejected"
        );
    }
}

#[test]
fn update_url_validation_and_error_projection_do_not_echo_sensitive_details() {
    let rejected = validate_update_download_url(
        "https://user:password@github.com/release.tar.gz?token=query-secret",
    )
    .expect_err("credential-bearing update URL must be rejected");
    assert!(!rejected.contains("user:password"));
    assert!(!rejected.contains("query-secret"));

    let projected = safe_system_update_error(
            "request failed for https://user:password@internal.test?q=secret; Authorization: Bearer upstream-secret",
        );
    assert_eq!(projected, "Update package download failed");
    assert!(!projected.contains("upstream-secret"));
    assert!(!projected.contains("user:password"));

    assert_eq!(
        safe_system_update_error("download failed: https://user:password@internal.test?q=secret"),
        "Update package download failed"
    );
    assert_eq!(
        safe_system_update_error("version directory missing: /opt/aether/releases/secret"),
        "Update installation failed"
    );
}

#[test]
fn update_rejects_archive_path_traversal() {
    assert!(validate_archive_entry_path(Path::new("bundle/bin/aether-gateway")).is_ok());
    assert!(validate_archive_entry_path(Path::new("./bundle/bin/aether-gateway")).is_err());
    assert!(validate_archive_entry_path(Path::new("../escape")).is_err());
    assert!(validate_archive_entry_path(Path::new("/tmp/escape")).is_err());
}

#[test]
fn update_rejects_archive_symlinks() {
    let staging = temp_test_dir("symlink");
    std::fs::create_dir_all(&staging).expect("staging dir should be created");
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), Compression::default());
    {
        let mut builder = tar::Builder::new(&mut encoder);
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        header.set_mode(0o777);
        header
            .set_link_name("/bin/sh")
            .expect("link name should be set");
        header.set_cksum();
        builder
            .append_data(&mut header, "bundle/bin/aether-gateway", std::io::empty())
            .expect("symlink entry should be appended");
        builder.finish().expect("tar builder should finish");
    }
    let tarball = encoder.finish().expect("gzip encoder should finish");

    let err = unpack_release_archive(&tarball, &staging).expect_err("archive should fail");

    assert!(err.contains("不支持的条目"));
    std::fs::remove_dir_all(staging).ok();
}

#[test]
fn update_rejects_duplicate_archive_paths() {
    let staging = temp_test_dir("duplicate-path");
    std::fs::create_dir_all(&staging).expect("staging dir should be created");
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), Compression::default());
    {
        let mut builder = tar::Builder::new(&mut encoder);
        for contents in [b"first".as_slice(), b"second".as_slice()] {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Regular);
            header.set_size(contents.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, "bundle/frontend/index.html", contents)
                .expect("duplicate fixture entry should be appended");
        }
        builder.finish().expect("tar builder should finish");
    }
    let tarball = encoder.finish().expect("gzip encoder should finish");

    let err =
        unpack_release_archive(&tarball, &staging).expect_err("duplicate archive path should fail");

    assert!(err.contains("重复路径"));
    std::fs::remove_dir_all(staging).ok();
}

#[test]
fn update_enforces_archive_entry_limit() {
    let staging = temp_test_dir("entry-limit");
    std::fs::create_dir_all(&staging).expect("staging dir should be created");
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), Compression::default());
    {
        let mut builder = tar::Builder::new(&mut encoder);
        for (path, contents) in [("bundle/one", b"one"), ("bundle/two", b"two")] {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Regular);
            header.set_size(contents.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, path, contents.as_slice())
                .expect("entry-limit fixture should be appended");
        }
        builder.finish().expect("tar builder should finish");
    }
    let tarball = encoder.finish().expect("gzip encoder should finish");

    let err = unpack_release_archive_with_limits(&tarball, &staging, 1, u64::MAX)
        .expect_err("archive entry limit should be enforced");

    assert!(err.contains("条目过多"));
    std::fs::remove_dir_all(staging).ok();
}

#[test]
fn update_rejects_group_or_world_writable_archive_members() {
    let staging = temp_test_dir("writable-member");
    std::fs::create_dir_all(&staging).expect("staging dir should be created");
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), Compression::default());
    {
        let mut builder = tar::Builder::new(&mut encoder);
        let contents = b"test-binary";
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(contents.len() as u64);
        header.set_mode(0o777);
        header.set_cksum();
        builder
            .append_data(
                &mut header,
                "bundle/bin/aether-gateway",
                contents.as_slice(),
            )
            .expect("writable fixture entry should be appended");
        builder.finish().expect("tar builder should finish");
    }
    let tarball = encoder.finish().expect("gzip encoder should finish");

    let err = unpack_release_archive(&tarball, &staging)
        .expect_err("writable archive member should fail");

    assert!(err.contains("不安全权限"));
    std::fs::remove_dir_all(staging).ok();
}

#[test]
fn update_preserves_existing_release_destination() {
    let dir = temp_test_dir("existing-release");
    let source = dir.join("prepared-v1.2.3");
    let release = dir.join("releases/v1.2.3");
    std::fs::create_dir_all(&source).expect("prepared release should be created");
    std::fs::create_dir_all(&release).expect("existing release should be created");
    let sentinel = release.join("keep");
    std::fs::write(&sentinel, b"known-good").expect("sentinel should be written");

    let err = rename_release_dir_noreplace(&source, &release)
        .expect_err("existing release must not be replaceable");

    assert!(err.contains("拒绝覆盖"));
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"known-good");
    assert!(source.is_dir(), "failed install must retain its source");
    std::fs::remove_dir_all(dir).ok();
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn update_preserves_existing_empty_release_destination() {
    let dir = temp_test_dir("existing-empty-release");
    let source = dir.join("prepared-v1.2.3");
    let release = dir.join("releases/v1.2.3");
    std::fs::create_dir_all(&source).expect("prepared release should be created");
    std::fs::create_dir_all(&release).expect("existing release should be created");

    let err = rename_release_dir_noreplace(&source, &release)
        .expect_err("existing empty release must not be replaceable");

    assert!(err.contains("拒绝覆盖"));
    assert!(
        release.is_dir(),
        "failed install must retain its destination"
    );
    assert!(source.is_dir(), "failed install must retain its source");
    std::fs::remove_dir_all(dir).ok();
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn update_atomically_installs_absent_release_destination() {
    let dir = temp_test_dir("new-release");
    let source = dir.join("prepared-v1.2.3");
    let release = dir.join("releases/v1.2.3");
    std::fs::create_dir_all(&source).expect("prepared release should be created");
    std::fs::create_dir_all(release.parent().unwrap()).expect("releases parent should be created");
    std::fs::write(source.join("sentinel"), b"prepared")
        .expect("prepared sentinel should be written");

    rename_release_dir_noreplace(&source, &release)
        .expect("absent release should install atomically");

    assert!(!source.exists());
    assert_eq!(
        std::fs::read(release.join("sentinel")).unwrap(),
        b"prepared"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[cfg(unix)]
#[test]
fn update_staging_directory_is_unique_private_and_non_destructive() {
    use std::os::unix::fs::PermissionsExt;

    let base = temp_test_dir("private-staging");
    std::fs::create_dir_all(&base).expect("base should be created");
    let legacy = base.join(format!(".prepare-v1.2.3-{}", std::process::id()));
    std::fs::create_dir(&legacy).expect("legacy staging should be created");
    std::fs::write(legacy.join("keep"), b"existing").expect("legacy sentinel should be written");

    let staging =
        create_release_staging_dir(&base, "v1.2.3").expect("unique staging should be created");

    assert_ne!(staging, legacy);
    assert_eq!(
        std::fs::metadata(&staging).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(std::fs::read(legacy.join("keep")).unwrap(), b"existing");
    std::fs::remove_dir_all(base).ok();
}

#[cfg(unix)]
#[test]
fn self_update_capability_requires_managed_writable_directories() {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let base = temp_test_dir("storage-capability");
    let current_release = base.join("releases/v1.2.3");
    write_release_payload(&current_release);
    symlink(&current_release, base.join("current")).expect("current link should be created");
    let base = std::fs::canonicalize(base).expect("base should canonicalize");
    std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o750)).unwrap();
    std::fs::set_permissions(
        base.join("releases"),
        std::fs::Permissions::from_mode(0o750),
    )
    .unwrap();

    assert!(self_update_storage_ready_at(&base));

    std::fs::set_permissions(
        base.join("releases"),
        std::fs::Permissions::from_mode(0o777),
    )
    .unwrap();
    assert!(!self_update_storage_ready_at(&base));

    std::fs::set_permissions(
        base.join("releases"),
        std::fs::Permissions::from_mode(0o750),
    )
    .unwrap();
    std::fs::remove_file(base.join("current")).unwrap();
    let outside = temp_test_dir("storage-capability-outside");
    std::fs::create_dir_all(&outside).unwrap();
    symlink(&outside, base.join("current")).expect("outside current link should be created");
    assert!(!self_update_storage_ready_at(&base));

    std::fs::remove_dir_all(base).ok();
    std::fs::remove_dir_all(outside).ok();
}

#[test]
fn update_verifies_sha256sum_for_asset_name() {
    let data = b"release-bytes";
    let mut hasher = Sha256::new();
    hasher.update(data);
    let expected: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let sums = format!("{expected}  aether-v1.2.3-linux-amd64.tar.gz\n");

    verify_sha256(
        data,
        &sums,
        "https://example.test/aether-v1.2.3-linux-amd64.tar.gz",
    )
    .expect("sha256 should match");

    let duplicate = format!(
            "{expected}  aether-v1.2.3-linux-amd64.tar.gz\n{expected} *aether-v1.2.3-linux-amd64.tar.gz\n"
        );
    assert!(verify_sha256(
        data,
        &duplicate,
        "https://example.test/aether-v1.2.3-linux-amd64.tar.gz",
    )
    .is_err());
    assert!(verify_sha256(
        data,
        "not-a-hash  aether-v1.2.3-linux-amd64.tar.gz\n",
        "https://example.test/aether-v1.2.3-linux-amd64.tar.gz",
    )
    .is_err());
}
