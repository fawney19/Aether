use super::{
    apply_restored_backup, BackupDecryptionKey, BackupRestoreLimits, BackupRestoreScope,
    RestoredBackupJson,
};
use crate::infrastructure::backup::executor::encrypt_backup_bytes;
use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;
use serde_json::json;

fn authenticated_users_backup() -> RestoredBackupJson {
    let object_key = "prod/aether-users-backup-20260830-120000.json.zst.aes256gcm";
    let compressed = zstd::stream::encode_all(
        serde_json::to_vec(&json!({
            "version": "1.5",
            "exported_at": "2026-08-30T12:00:00Z",
            "users": [],
            "standalone_keys": [],
        }))
        .expect("test backup should serialize")
        .as_slice(),
        0,
    )
    .expect("test backup should compress");
    let (envelope, _) = encrypt_backup_bytes(DEVELOPMENT_ENCRYPTION_KEY, object_key, &compressed)
        .expect("test backup should encrypt");
    super::restore_backup_json(
        object_key,
        &envelope,
        &[BackupDecryptionKey::current(DEVELOPMENT_ENCRYPTION_KEY)
            .expect("test restore key should build")],
        BackupRestoreLimits::default(),
    )
    .expect("test backup should authenticate")
}

#[tokio::test]
async fn authenticated_backup_cannot_be_applied_to_a_different_scope() {
    let restored = authenticated_users_backup();

    let error = apply_restored_backup(
        &crate::AppState::new().expect("test state should build"),
        restored,
        BackupRestoreScope::Config,
        None,
    )
    .await
    .expect_err("scope mismatch must fail before database access");

    assert_eq!(
            error.to_string(),
            "backup database apply failed: authenticated users backup cannot be applied to config scope"
        );
}

#[tokio::test]
async fn authenticated_backup_apply_uses_the_shared_system_import_lock() {
    let app = crate::AppState::new().expect("test state should build");
    let lock = crate::api::admin_api::try_acquire_admin_system_import_lease(&app)
        .await
        .expect("test should acquire the shared import lease");

    let error = apply_restored_backup(
        &app,
        authenticated_users_backup(),
        BackupRestoreScope::Users,
        None,
    )
    .await
    .expect_err("restore must not interleave with another system import");

    assert_eq!(
        error.to_string(),
        "backup database apply failed: another system import or restore is already running"
    );
    crate::api::admin_api::release_admin_system_import_lease(&app, &lock).await;
}
