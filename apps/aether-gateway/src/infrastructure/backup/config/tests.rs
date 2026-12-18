use super::super::schedule::BackupScheduleUnit;
use super::super::scopes::BackupScope;
use super::S3BackupConfig;

#[test]
fn parses_minimal_valid_s3_backup_config() {
    let entries = serde_json::json!({
        "backup_s3_enabled": true,
        "backup_s3_scope": "data",
        "backup_s3_endpoint": "https://s3.example.com",
        "backup_s3_region": "auto",
        "backup_s3_bucket": "aether-backups",
        "backup_s3_prefix": "prod/",
        "backup_s3_access_key_id": "access",
        "backup_s3_secret_access_key": "secret",
        "backup_s3_path_style": true,
        "backup_s3_compression": "zstd",
        "backup_s3_schedule_unit": "days",
        "backup_s3_schedule_interval": 1,
        "backup_s3_schedule_hour": 3,
        "backup_s3_schedule_minute": 15,
        "backup_s3_retention_count": 7
    });

    let config =
        S3BackupConfig::from_json_map(entries.as_object().unwrap()).expect("config should parse");

    assert_eq!(config.scope, BackupScope::Data);
    assert_eq!(config.bucket, "aether-backups");
    assert_eq!(config.prefix, "prod/");
    assert_eq!(config.schedule.unit, BackupScheduleUnit::Days);
    assert_eq!(config.retention_count, 7);
}

#[test]
fn rejects_missing_bucket_for_backup() {
    let entries = serde_json::json!({
        "backup_s3_enabled": true,
        "backup_s3_endpoint": "https://s3.example.com",
        "backup_s3_access_key_id": "access",
        "backup_s3_secret_access_key": "secret"
    });

    let err = S3BackupConfig::from_json_map(entries.as_object().unwrap())
        .expect_err("bucket is required");

    assert!(err.to_string().contains("Bucket"));
}

#[test]
fn parses_disabled_default_s3_backup_config_with_null_credentials() {
    let entries = serde_json::json!({
        "backup_s3_enabled": false,
        "backup_s3_scope": "data",
        "backup_s3_endpoint": null,
        "backup_s3_region": "auto",
        "backup_s3_bucket": null,
        "backup_s3_prefix": "aether/backups/",
        "backup_s3_access_key_id": null,
        "backup_s3_secret_access_key": null,
        "backup_s3_path_style": true,
        "backup_s3_compression": "zstd",
        "backup_s3_schedule_unit": "days",
        "backup_s3_schedule_interval": 1,
        "backup_s3_schedule_hour": 3,
        "backup_s3_schedule_minute": 0,
        "backup_s3_schedule_weekday": 1,
        "backup_s3_schedule_month_day": 1,
        "backup_s3_retention_count": 7
    });

    let config = S3BackupConfig::from_json_map(entries.as_object().unwrap())
        .expect("disabled default config should parse");

    assert_eq!(config.enabled, false);
    assert_eq!(config.endpoint, "");
    assert_eq!(config.bucket, "");
    assert_eq!(config.access_key_id, "");
    assert_eq!(config.secret_access_key, "");
    assert_eq!(config.schedule.unit, BackupScheduleUnit::Days);
}

#[test]
fn rejects_invalid_schedule_numbers() {
    let cases = [
        ("backup_s3_schedule_interval", 0, "Interval"),
        ("backup_s3_schedule_minute", 60, "Minute"),
        ("backup_s3_schedule_hour", 24, "Hour"),
        ("backup_s3_schedule_weekday", 0, "Weekday"),
        ("backup_s3_schedule_month_day", 32, "Month Day"),
        ("backup_s3_retention_count", 0, "Retention"),
    ];

    for (key, value, label) in cases {
        let mut entries = serde_json::json!({
            "backup_s3_enabled": true,
            "backup_s3_endpoint": "https://s3.example.com",
            "backup_s3_bucket": "aether-backups",
            "backup_s3_access_key_id": "access",
            "backup_s3_secret_access_key": "secret"
        });
        entries.as_object_mut().unwrap().insert(
            key.to_string(),
            serde_json::Value::Number(serde_json::Number::from(value)),
        );

        let err = S3BackupConfig::from_json_map(entries.as_object().unwrap())
            .expect_err("invalid numeric config should fail");

        assert!(
            err.to_string().contains(label),
            "{key} should mention {label}, got {err}"
        );
    }
}

#[test]
fn rejects_non_string_endpoint_config() {
    let entries = serde_json::json!({
        "backup_s3_enabled": true,
        "backup_s3_endpoint": {"url": "https://s3.example.com"},
        "backup_s3_bucket": "aether-backups",
        "backup_s3_access_key_id": "access",
        "backup_s3_secret_access_key": "secret"
    });

    let err = S3BackupConfig::from_json_map(entries.as_object().unwrap())
        .expect_err("endpoint object should fail");

    assert!(err.to_string().contains("Endpoint"));
}

#[test]
fn rejects_insecure_or_credential_bearing_endpoints() {
    for endpoint in [
        "http://s3.example.com",
        "https://user:password@s3.example.com",
        "https://s3.example.com?token=secret",
        "https://s3.example.com/#fragment",
    ] {
        let entries = serde_json::json!({
            "backup_s3_enabled": true,
            "backup_s3_endpoint": endpoint,
            "backup_s3_bucket": "aether-backups",
            "backup_s3_access_key_id": "access",
            "backup_s3_secret_access_key": "secret"
        });

        let error = S3BackupConfig::from_json_map(entries.as_object().unwrap())
            .expect_err("unsafe endpoint should fail closed");
        assert!(error.to_string().contains("Endpoint"));
    }
}

#[test]
fn debug_output_does_not_expose_s3_credentials() {
    let entries = serde_json::json!({
        "backup_s3_enabled": true,
        "backup_s3_endpoint": "https://s3.example.com/path",
        "backup_s3_bucket": "aether-backups",
        "backup_s3_access_key_id": "access-key-value",
        "backup_s3_secret_access_key": "secret-key-value"
    });
    let config =
        S3BackupConfig::from_json_map(entries.as_object().unwrap()).expect("config should parse");

    let debug = format!("{config:?}");
    assert!(debug.contains("https://s3.example.com"));
    assert!(!debug.contains("/path"));
    assert!(!debug.contains("access-key-value"));
    assert!(!debug.contains("secret-key-value"));
}

#[test]
fn canonicalizes_s3_backup_prefix_once() {
    let entries = serde_json::json!({
        "backup_s3_enabled": true,
        "backup_s3_endpoint": "https://s3.example.com",
        "backup_s3_bucket": "aether-backups",
        "backup_s3_prefix": "/prod/backups//",
        "backup_s3_access_key_id": "access",
        "backup_s3_secret_access_key": "secret"
    });
    let config = S3BackupConfig::from_json_map(entries.as_object().unwrap())
        .expect("prefix should be canonicalized");

    assert_eq!(config.prefix, "prod/backups/");

    for invalid_prefix in ["prod//backups", "prod/../backups", "prod\\backups"] {
        let mut entries = entries.clone();
        entries["backup_s3_prefix"] = serde_json::json!(invalid_prefix);
        assert!(S3BackupConfig::from_json_map(entries.as_object().unwrap()).is_err());
    }
}

#[test]
fn applies_default_values_from_system_config_contract() {
    let entries = serde_json::json!({
        "backup_s3_endpoint": "https://s3.example.com",
        "backup_s3_bucket": "aether-backups",
        "backup_s3_access_key_id": "access",
        "backup_s3_secret_access_key": "secret"
    });

    let config = S3BackupConfig::from_json_map(entries.as_object().unwrap())
        .expect("config should parse with defaults");

    assert_eq!(config.scope, BackupScope::Data);
    assert_eq!(config.region, "auto");
    assert_eq!(config.user_agent, "rclone/v1.68.0");
    assert_eq!(config.prefix, "aether/backups/");
    assert_eq!(config.path_style, true);
    assert_eq!(config.compression, "zstd");
    assert_eq!(config.schedule.unit, BackupScheduleUnit::Days);
    assert_eq!(config.schedule.interval, 1);
    assert_eq!(config.schedule.hour, 3);
    assert_eq!(config.schedule.minute, 0);
    assert_eq!(config.schedule.weekday, 1);
    assert_eq!(config.schedule.month_day, 1);
    assert_eq!(config.retention_count, 7);
}
