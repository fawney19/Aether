use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use aether_crypto::{encrypt_python_fernet_plaintext, DEVELOPMENT_ENCRYPTION_KEY};
use aether_data_contracts::repository::background_tasks::{
    BackgroundTaskKind, BackgroundTaskStatus, StoredBackgroundTaskRun,
};
use aether_data_runtime::repository::background_tasks::InMemoryBackgroundTaskRepository;

use crate::api::handlers::shared::decrypt_system_config_secret;
use crate::background::task_runtime::{now_unix_secs, TASK_KEY_SYSTEM_S3_BACKUP};
use crate::data::GatewayDataState;
use crate::state::AppState;

#[test]
fn backup_lock_renewal_requires_ownership_and_preserves_backend_errors() {
    assert!(matches!(
        super::require_successful_backup_lock_renewal::<Infallible>(Ok(true)),
        Ok(())
    ));
    assert!(matches!(
        super::require_successful_backup_lock_renewal::<Infallible>(Ok(false)),
        Err(super::BackupLockRenewalFailure::Lost)
    ));
    assert!(matches!(
        super::require_successful_backup_lock_renewal(Err("redis unavailable")),
        Err(super::BackupLockRenewalFailure::Backend(
            "redis unavailable"
        ))
    ));
}

#[tokio::test]
async fn lost_backup_lock_stops_race_without_publishing_backup_result() {
    let destructive_stage_reached = Arc::new(AtomicBool::new(false));
    let destructive_stage_for_backup = Arc::clone(&destructive_stage_reached);
    let backup = async move {
        std::future::pending::<()>().await;
        destructive_stage_for_backup.store(true, Ordering::Release);
        Ok::<(), super::S3BackupTaskError>(())
    };
    let heartbeat = tokio::spawn(async {});
    let outcome = super::race_backup_with_lock_heartbeat(backup, heartbeat).await;
    assert!(matches!(
        outcome,
        super::BackupLockRaceOutcome::LeaseLost(Ok(()))
    ));
    assert!(!destructive_stage_reached.load(Ordering::Acquire));
}

#[tokio::test]
async fn completed_heartbeat_wins_when_backup_completion_is_also_ready() {
    let heartbeat = tokio::spawn(async {});
    tokio::task::yield_now().await;

    let outcome = super::race_backup_with_lock_heartbeat(async { 42_u8 }, heartbeat).await;

    assert!(matches!(
        outcome,
        super::BackupLockRaceOutcome::LeaseLost(Ok(()))
    ));
}

#[tokio::test]
async fn s3_backup_snapshot_refuses_to_overlap_system_import() {
    let app = AppState::new().expect("app state should build");
    let lease = crate::api::admin_api::try_acquire_admin_system_import_lease(&app)
        .await
        .expect("test should acquire the system import lease");

    let error = super::build_s3_backup_payload_exclusively(
        &app,
        crate::infrastructure::backup::scopes::BackupScope::Config,
    )
    .await
    .expect_err("backup snapshot must not overlap a system import");

    crate::api::admin_api::release_admin_system_import_lease(&app, &lease).await;
    assert_eq!(error.status(), axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error.detail(), super::S3_BACKUP_INTERNAL_ERROR_DETAIL);
}

fn valid_s3_backup_config_values() -> Vec<(String, serde_json::Value)> {
    vec![
        (
            "backup_s3_endpoint".to_string(),
            serde_json::json!("https://s3.example.com"),
        ),
        (
            "backup_s3_bucket".to_string(),
            serde_json::json!("aether-backups"),
        ),
        ("backup_s3_prefix".to_string(), serde_json::json!("prod/")),
        (
            "backup_s3_access_key_id".to_string(),
            serde_json::json!("access-key-id"),
        ),
        (
            "backup_s3_secret_access_key".to_string(),
            serde_json::json!(encrypt_python_fernet_plaintext(
                DEVELOPMENT_ENCRYPTION_KEY,
                "secret"
            )
            .expect("test secret should encrypt")),
        ),
    ]
}

#[tokio::test]
async fn legacy_plaintext_s3_secret_is_migrated_when_config_loads() {
    let plaintext = "legacy-s3-secret-access-key";
    let mut entries = valid_s3_backup_config_values();
    entries
        .iter_mut()
        .find(|(key, _)| key == "backup_s3_secret_access_key")
        .expect("secret config fixture should exist")
        .1 = serde_json::json!(plaintext);
    let app = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled()
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY)
                .with_system_config_values_for_tests(entries),
        );

    let values = super::load_s3_backup_config_values(&app)
        .await
        .expect("legacy S3 config should load");
    assert_eq!(
        values.get("backup_s3_secret_access_key"),
        Some(&serde_json::json!(plaintext))
    );

    let stored = app
        .read_system_config_json_value_strong("backup_s3_secret_access_key")
        .await
        .expect("stored S3 secret should read")
        .and_then(|value| value.as_str().map(ToOwned::to_owned))
        .expect("stored S3 secret should remain a string");
    assert_ne!(stored, plaintext);
    assert_eq!(
        decrypt_system_config_secret(&app, "backup_s3_secret_access_key", &stored)
            .expect("migrated S3 secret should decrypt"),
        plaintext
    );
}

#[tokio::test]
async fn undecryptable_s3_fernet_secret_fails_closed() {
    let plaintext = "s3-secret-from-unavailable-key";
    let ciphertext = encrypt_python_fernet_plaintext("unavailable-s3-key", plaintext)
        .expect("unknown-key fixture should encrypt");
    let mut entries = valid_s3_backup_config_values();
    entries
        .iter_mut()
        .find(|(key, _)| key == "backup_s3_secret_access_key")
        .expect("secret config fixture should exist")
        .1 = serde_json::json!(ciphertext.clone());
    let app = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled()
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY)
                .with_system_config_values_for_tests(entries),
        );

    let error = super::load_s3_backup_config_values(&app)
        .await
        .expect_err("unknown-key S3 ciphertext must fail closed");
    let error_text = error.to_string();
    assert!(!error_text.contains(plaintext));
    assert!(!error_text.contains(&ciphertext));
    assert_eq!(
        app.read_system_config_json_value_strong("backup_s3_secret_access_key")
            .await
            .expect("stored S3 secret should read"),
        Some(serde_json::json!(ciphertext))
    );
}

#[test]
fn gateway_dependency_errors_are_not_exposed_to_backup_clients() {
    let error = super::S3BackupTaskError::from(crate::GatewayError::Internal(
        "postgresql://admin:database-secret@db.internal/aether".to_string(),
    ));

    assert_eq!(
        error.status(),
        axum::http::StatusCode::INTERNAL_SERVER_ERROR
    );
    assert_eq!(error.detail(), super::S3_BACKUP_INTERNAL_ERROR_DETAIL);
    assert!(!error.detail().contains("database-secret"));
}

fn stored_s3_backup_run(status: BackgroundTaskStatus) -> StoredBackgroundTaskRun {
    let now = now_unix_secs();
    StoredBackgroundTaskRun {
        id: "existing-s3-backup-run".to_string(),
        task_key: TASK_KEY_SYSTEM_S3_BACKUP.to_string(),
        kind: BackgroundTaskKind::Scheduled,
        trigger: "manual".to_string(),
        status,
        attempt: 1,
        max_attempts: 1,
        owner_instance: Some("test-instance".to_string()),
        progress_percent: 5,
        progress_message: Some("running".to_string()),
        payload_json: None,
        result_json: None,
        error_message: None,
        cancel_requested: false,
        created_by: Some("admin".to_string()),
        created_at_unix_secs: now,
        started_at_unix_secs: Some(now),
        finished_at_unix_secs: None,
        updated_at_unix_secs: now,
    }
}

#[tokio::test]
async fn start_s3_backup_task_rejects_missing_bucket_for_manual_run() {
    let app = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled().with_system_config_values_for_tests(vec![(
                "backup_s3_endpoint".to_string(),
                serde_json::json!("https://s3.example.com"),
            )]),
        );

    let err = super::start_s3_backup_task(app, "manual", Some("admin-user-123"))
        .await
        .expect_err("missing bucket should reject the backup run");

    assert_eq!(err.status(), axum::http::StatusCode::BAD_REQUEST);
    assert!(err.to_string().contains("Bucket"));
}

#[tokio::test]
async fn start_s3_backup_task_requires_background_task_storage() {
    let app = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled()
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY)
                .with_system_config_values_for_tests(valid_s3_backup_config_values()),
        );

    let err = super::start_s3_backup_task(app, "manual", Some("admin-user-123"))
        .await
        .expect_err("manual backup should require observable background task storage");

    assert_eq!(err.status(), axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert!(err.to_string().contains("后台任务存储"));
}

#[tokio::test]
async fn start_s3_backup_task_rejects_when_same_task_is_active() {
    let repository = Arc::new(InMemoryBackgroundTaskRepository::seed_runs([
        stored_s3_backup_run(BackgroundTaskStatus::Running),
    ]));
    let app = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled()
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY)
                .with_system_config_values_for_tests(valid_s3_backup_config_values())
                .with_background_task_repository_for_tests(repository),
        );

    let err = super::start_s3_backup_task(app, "manual", Some("admin-user-123"))
        .await
        .expect_err("manual backup should reject duplicate active runs");

    assert_eq!(err.status(), axum::http::StatusCode::CONFLICT);
    assert!(err.to_string().contains("已有 S3 备份任务正在执行"));
}

#[tokio::test]
async fn active_s3_backup_detection_blocks_queued_runs() {
    let repository = Arc::new(InMemoryBackgroundTaskRepository::seed_runs([
        stored_s3_backup_run(BackgroundTaskStatus::Queued),
    ]));
    let app = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled().with_background_task_repository_for_tests(repository),
        );

    assert!(super::has_active_s3_backup_task(&app)
        .await
        .expect("active task lookup should succeed"));
}

#[tokio::test]
async fn active_s3_backup_detection_ignores_cancelled_and_stale_runs() {
    let now = now_unix_secs();
    let mut stale = stored_s3_backup_run(BackgroundTaskStatus::Running);
    stale.id = "stale-s3-backup-run".to_string();
    stale.updated_at_unix_secs = now
        .saturating_sub(super::S3_BACKUP_ACTIVE_TASK_STALE_AFTER_SECS)
        .saturating_sub(1);
    let mut cancelled = stored_s3_backup_run(BackgroundTaskStatus::Queued);
    cancelled.id = "cancelled-s3-backup-run".to_string();
    cancelled.cancel_requested = true;
    let repository = Arc::new(InMemoryBackgroundTaskRepository::seed_runs([
        stale, cancelled,
    ]));
    let app = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled().with_background_task_repository_for_tests(repository),
        );

    assert!(!super::has_active_s3_backup_task(&app)
        .await
        .expect("active task lookup should succeed"));
}

#[tokio::test]
async fn queued_s3_backup_task_payload_does_not_include_secret() {
    let app = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled()
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY)
                .with_system_config_values_for_tests(valid_s3_backup_config_values()),
        );
    let values = super::load_s3_backup_config_values(&app)
        .await
        .expect("config should load");
    let config = super::S3BackupConfig::from_json_map(&values)
        .expect("config should parse for payload test");

    let payload = super::s3_backup_task_payload_json(&config, "manual", None);

    assert!(payload.get("bucket").is_none());
    assert!(payload.get("prefix").is_none());
    assert_eq!(payload["scope"], serde_json::json!("data"));
    assert_eq!(payload["trigger"], serde_json::json!("manual"));
    assert!(!payload.to_string().contains("secret"));
}

#[test]
fn scheduled_backup_slot_records_only_successful_scheduled_runs() {
    assert_eq!(
        super::scheduled_backup_slot_to_record(Some("days:2026-05-24T19:00:00Z"), true),
        Some("days:2026-05-24T19:00:00Z".to_string())
    );
    assert_eq!(
        super::scheduled_backup_slot_to_record(Some("days:2026-05-24T19:00:00Z"), false),
        None
    );
    assert_eq!(super::scheduled_backup_slot_to_record(None, true), None);
    assert_eq!(
        super::scheduled_backup_slot_to_record(Some("  "), true),
        None
    );
}

#[tokio::test]
async fn record_scheduled_backup_slot_updates_system_config() {
    let app = AppState::new()
        .expect("app state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled()
                .with_system_config_values_for_tests(Vec::<(String, serde_json::Value)>::new()),
        );

    super::record_scheduled_backup_slot(&app, "days:2026-05-24T19:00:00Z")
        .await
        .expect("slot record should write system config");

    assert_eq!(
        app.read_system_config_json_value(super::super::S3_BACKUP_LAST_SLOT_KEY)
            .await
            .expect("slot config should be readable"),
        Some(serde_json::json!("days:2026-05-24T19:00:00Z"))
    );
}
