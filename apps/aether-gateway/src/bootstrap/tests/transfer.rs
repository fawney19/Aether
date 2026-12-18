use super::*;

#[test]
fn data_copy_requires_tls_for_remote_sql_but_preserves_loopback_compatibility() {
    let remote_postgres = copy_database_config(
        DatabaseDriverArg::Postgres,
        "postgres://user:pass@db.example/aether",
        "source",
        false,
    )
    .expect("remote postgres config should build");
    assert!(remote_postgres.pool.require_ssl);

    for url in [
        "postgres://user:pass@localhost/aether",
        "postgres://user:pass@127.42.17.9/aether",
        "postgres://user:pass@[::1]/aether",
        "postgres://user:pass@[::ffff:127.0.0.1]/aether",
    ] {
        let config = copy_database_config(DatabaseDriverArg::Postgres, url, "source", false)
            .expect("literal loopback config should build");
        assert!(
            !config.pool.require_ssl,
            "loopback URL unexpectedly requires TLS: {url}"
        );
    }

    let explicitly_insecure = copy_database_config(
        DatabaseDriverArg::Postgres,
        "postgres://user:pass@db.example/aether",
        "source",
        true,
    )
    .expect("explicit insecure opt-out should build");
    assert!(!explicitly_insecure.pool.require_ssl);
}

#[test]
fn data_copy_tls_policy_is_conservative_for_non_loopback_and_query_hosts() {
    let query_remote = copy_database_config(
        DatabaseDriverArg::Postgres,
        "postgres:///aether?host=db.example",
        "source",
        false,
    )
    .expect("query-host postgres config should build");
    assert!(query_remote.pool.require_ssl);

    let authority_loopback_query_remote = copy_database_config(
        DatabaseDriverArg::Postgres,
        "postgres://user:pass@localhost/aether?host=db.example",
        "source",
        false,
    )
    .expect("query-host override config should build");
    assert!(authority_loopback_query_remote.pool.require_ssl);

    let authority_loopback_hostaddr_remote = copy_database_config(
        DatabaseDriverArg::Postgres,
        "postgres://user:pass@localhost/aether?hostaddr=192.0.2.10",
        "source",
        false,
    )
    .expect("hostaddr override config should build");
    assert!(authority_loopback_hostaddr_remote.pool.require_ssl);

    let query_loopback = copy_database_config(
        DatabaseDriverArg::Postgres,
        "postgres://user:pass@db.example/aether?host=127.0.0.1",
        "source",
        false,
    )
    .expect("query-loopback config should build");
    assert!(!query_loopback.pool.require_ssl);

    let hostless = copy_database_config(
        DatabaseDriverArg::Postgres,
        "postgres:///aether",
        "source",
        false,
    )
    .expect("hostless postgres config should build");
    // SQLx resolves a hostless PostgreSQL URL to its local socket or
    // localhost default; that path is safe to keep plaintext for local
    // development, just like an explicit loopback URL.
    assert!(!hostless.pool.require_ssl);
}

#[test]
fn data_copy_cli_accepts_independent_insecure_opt_outs() {
    let parsed = Args::try_parse_from([
        "aether-gateway",
        "copy",
        "--source-driver",
        "postgres",
        "--source-url",
        "postgres://user:pass@db.example/aether",
        "--source-allow-insecure",
        "--target-driver",
        "postgres",
        "--target-url",
        "postgres://user:pass@db.example/aether",
    ])
    .expect("copy command should parse endpoint-specific TLS flags");

    let Some(DataCommand::Copy(copy)) = parsed.command else {
        panic!("expected copy command");
    };
    assert!(copy.source_allow_insecure);
    assert!(!copy.target_allow_insecure);
    assert!(!copy.preserve_credentials);
}

#[test]
fn data_import_and_copy_require_explicit_credential_preservation() {
    for preserve in [false, true] {
        let mut import_args = vec!["aether-gateway", "import", "--input", "trusted.jsonl"];
        let mut copy_args = vec![
            "aether-gateway",
            "copy",
            "--source-driver",
            "postgres",
            "--source-url",
            "postgres://localhost/source",
            "--target-driver",
            "postgres",
            "--target-url",
            "postgres://localhost/target",
        ];
        if preserve {
            import_args.push("--preserve-credentials");
            copy_args.push("--preserve-credentials");
        }
        let Some(DataCommand::Import(import)) = Args::try_parse_from(import_args).unwrap().command
        else {
            panic!("expected import command");
        };
        let Some(DataCommand::Copy(copy)) = Args::try_parse_from(copy_args).unwrap().command else {
            panic!("expected copy command");
        };
        assert_eq!(import.preserve_credentials, preserve);
        assert_eq!(copy.preserve_credentials, preserve);
    }
}

#[cfg(unix)]
#[test]
fn database_export_output_is_private_atomic_and_no_clobber_by_default() {
    use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};

    let root = std::env::temp_dir().join(format!(
        "aether-data-export-output-test-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    let output = root.join("export.jsonl");

    write_atomic_private_export(&output, b"first\n", false).unwrap();
    let metadata = std::fs::symlink_metadata(&output).unwrap();
    assert_eq!(metadata.mode() & 0o777, 0o600);
    assert_eq!(metadata.nlink(), 1);
    assert!(write_atomic_private_export(&output, b"second\n", false).is_err());
    assert_eq!(std::fs::read(&output).unwrap(), b"first\n");

    write_atomic_private_export(&output, b"second\n", true).unwrap();
    assert_eq!(std::fs::read(&output).unwrap(), b"second\n");

    let victim = root.join("victim");
    std::fs::write(&victim, b"known-good").unwrap();
    std::fs::remove_file(&output).unwrap();
    symlink(&victim, &output).unwrap();
    assert!(write_atomic_private_export(&output, b"replace\n", true).is_err());
    assert_eq!(std::fs::read(&victim).unwrap(), b"known-good");

    std::fs::remove_file(&output).unwrap();
    std::fs::hard_link(&victim, &output).unwrap();
    assert!(write_atomic_private_export(&output, b"replace\n", true).is_err());
    assert_eq!(std::fs::read(&victim).unwrap(), b"known-good");

    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn database_export_rejects_an_unsafe_symbolic_link_parent_target() {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let root = std::env::temp_dir().join(format!(
        "aether-data-export-parent-link-test-{}",
        uuid::Uuid::new_v4()
    ));
    let real_parent = root.join("real");
    let linked_parent = root.join("linked");
    std::fs::create_dir_all(&real_parent).unwrap();
    // A symlink into a directory writable by other users must not become
    // an escape hatch for the private export.
    std::fs::set_permissions(&real_parent, std::fs::Permissions::from_mode(0o777)).unwrap();
    symlink(&real_parent, &linked_parent).unwrap();

    let output = linked_parent.join("export.jsonl");
    assert!(write_atomic_private_export(&output, b"must not be written", false).is_err());
    assert!(!real_parent.join("export.jsonl").exists());

    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn database_import_input_is_bounded_and_rejects_final_symlinks() {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let root = std::env::temp_dir().join(format!(
        "aether-data-import-input-test-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();

    let input = root.join("input.jsonl");
    std::fs::write(&input, b"0123456789").unwrap();
    let error = read_data_import_input_with_limit(&input, 4)
        .expect_err("an input larger than the configured limit must be rejected");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(error.to_string().contains("4 byte limit"));

    let target = root.join("target.jsonl");
    std::fs::write(&target, b"safe\n").unwrap();
    let link = root.join("input-link.jsonl");
    symlink(&target, &link).unwrap();
    let error = read_data_import_input_with_limit(&link, 1024)
        .expect_err("a final symbolic link must not be followed");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(error.to_string().contains("must not be a symbolic link"));

    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn database_import_input_rejects_fifo_without_blocking() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    let root = std::env::temp_dir().join(format!(
        "aether-data-import-fifo-test-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    let fifo = root.join("input.fifo");
    let fifo_name = CString::new(fifo.as_os_str().as_bytes()).unwrap();
    let result = unsafe { libc::mkfifo(fifo_name.as_ptr(), 0o600) };
    assert_eq!(
        result,
        0,
        "mkfifo failed: {}",
        std::io::Error::last_os_error()
    );

    // O_NONBLOCK in open_data_import_file means this call reaches the
    // regular-file check immediately even when no FIFO writer exists.
    let error = read_data_import_input_with_limit(&fifo, 1024)
        .expect_err("FIFO input must be rejected before reading");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(error.to_string().contains("regular file"));

    std::fs::remove_dir_all(root).unwrap();
}
