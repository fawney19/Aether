use super::BackupScope;

#[test]
fn backup_scope_matches_export_routes_and_object_prefixes() {
    assert_eq!(BackupScope::Config.as_config_value(), "config");
    assert_eq!(BackupScope::Users.as_config_value(), "users");
    assert_eq!(BackupScope::Data.as_config_value(), "data");

    assert_eq!(BackupScope::Config.route_kind(), "config_export");
    assert_eq!(BackupScope::Users.route_kind(), "users_export");
    assert_eq!(BackupScope::Data.route_kind(), "data_export");

    assert_eq!(BackupScope::Config.file_stem(), "aether-config-backup");
    assert_eq!(BackupScope::Users.file_stem(), "aether-users-backup");
    assert_eq!(BackupScope::Data.file_stem(), "aether-data-backup");

    assert_eq!(
        BackupScope::Config.object_key("prod/", "20260524-031500"),
        "prod/aether-config-backup-20260524-031500.json.zst.aes256gcm"
    );
    assert_eq!(
        BackupScope::Users.object_key("prod/", "20260524-031500"),
        "prod/aether-users-backup-20260524-031500.json.zst.aes256gcm"
    );
    assert_eq!(
        BackupScope::Data.object_key("prod/", "20260524-031500"),
        "prod/aether-data-backup-20260524-031500.json.zst.aes256gcm"
    );
}

#[test]
fn retention_filter_only_matches_same_scope() {
    let keys = vec![
        "prod/aether-config-backup-20260524-010000.json.zst".to_string(),
        "prod/aether-users-backup-20260524-010000.json.zst.aes256gcm".to_string(),
        "prod/aether-data-backup-20260524-010000.json.zst".to_string(),
        "prod/random.json.zst".to_string(),
    ];

    let matched = BackupScope::Users.matching_backup_keys("prod/", keys);

    assert_eq!(
        matched,
        vec!["prod/aether-users-backup-20260524-010000.json.zst.aes256gcm"]
    );
}

#[test]
fn retention_filter_requires_aether_timestamp_format() {
    let collision_digest = "a".repeat(64);
    let keys = vec![
        "prod/aether-users-backup-20260524-010000.json.zst".to_string(),
        format!("prod/aether-users-backup-20260524-010000-{collision_digest}.json.zst.aes256gcm"),
        "prod/aether-users-backup-foo.json.zst".to_string(),
        "prod/aether-users-backup-2026052-010000.json.zst".to_string(),
        "prod/aether-users-backup-202605240-010000.json.zst".to_string(),
        "prod/aether-users-backup-20260524-01000.json.zst".to_string(),
        "prod/aether-users-backup-20260524-0100000.json.zst".to_string(),
        "prod/aether-users-backup-20260524010000.json.zst".to_string(),
        "prod/aether-users-backup-2026052a-010000.json.zst".to_string(),
        "prod/aether-users-backup-20260524-01000x.json.zst".to_string(),
        "prod/aether-users-backup-20260524-010000-short.json.zst.aes256gcm".to_string(),
    ];

    let matched = BackupScope::Users.matching_backup_keys("prod/", keys);

    assert_eq!(
        matched,
        vec![
            "prod/aether-users-backup-20260524-010000.json.zst".to_string(),
            format!(
                "prod/aether-users-backup-20260524-010000-{collision_digest}.json.zst.aes256gcm"
            ),
        ]
    );
}

#[test]
fn backup_key_prefix_boundaries_are_exact() {
    assert_eq!(
        BackupScope::Config.object_key("", "20260524-031500"),
        "aether-config-backup-20260524-031500.json.zst.aes256gcm"
    );
    assert_eq!(
        BackupScope::Config.object_key("prod", "20260524-031500"),
        "prod/aether-config-backup-20260524-031500.json.zst.aes256gcm"
    );

    let keys = vec![
        "prod/aether-config-backup-20260524-010000.json.zst".to_string(),
        "prod//aether-config-backup-20260524-010000.json.zst".to_string(),
        "prod-backups/aether-config-backup-20260524-010000.json.zst".to_string(),
        "prod/aether-config-backup-20260524-010000.json".to_string(),
        "prod/aether-config-backup-.json.zst".to_string(),
        "aether-config-backup-20260524-010000.json.zst".to_string(),
    ];

    let matched = BackupScope::Config.matching_backup_keys("prod", keys);

    assert_eq!(
        matched,
        vec!["prod/aether-config-backup-20260524-010000.json.zst"]
    );
}

#[test]
fn encrypted_object_key_parser_binds_scope_and_rejects_path_traversal() {
    let collision_digest = "a".repeat(64);
    assert_eq!(
        BackupScope::from_encrypted_object_key(
            "prod/aether-config-backup-20260524-010000.json.zst.aes256gcm"
        ),
        Some(BackupScope::Config)
    );
    assert_eq!(
        BackupScope::from_encrypted_object_key(&format!(
            "prod/aether-users-backup-20260524-010000-{collision_digest}.json.zst.aes256gcm"
        )),
        Some(BackupScope::Users)
    );
    for key in [
        "../aether-data-backup-20260524-010000.json.zst.aes256gcm",
        "/aether-data-backup-20260524-010000.json.zst.aes256gcm",
        "prod//aether-data-backup-20260524-010000.json.zst.aes256gcm",
        "prod/./aether-data-backup-20260524-010000.json.zst.aes256gcm",
        "prod\\aether-data-backup-20260524-010000.json.zst.aes256gcm",
        "prod/aether-data-backup-invalid.json.zst.aes256gcm",
        "prod/unrelated-20260524-010000.json.zst.aes256gcm",
    ] {
        assert_eq!(
            BackupScope::from_encrypted_object_key(key),
            None,
            "unsafe or unrelated key: {key}"
        );
    }
}
