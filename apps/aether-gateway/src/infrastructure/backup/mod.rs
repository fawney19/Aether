pub(crate) mod config;
pub(crate) mod executor;
pub(crate) mod schedule;
pub(crate) mod scopes;
pub(crate) mod store;
pub(crate) mod task;
pub(crate) mod worker;

pub use executor::{
    restore_backup_json, BackupDecryptionKey, BackupRestoreError, BackupRestoreLimits,
    RestoredBackupJson, DEFAULT_BACKUP_MAX_ENCRYPTED_BYTES, DEFAULT_BACKUP_MAX_JSON_BYTES,
};

use axum::body::Bytes;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupRestoreScope {
    Config,
    Users,
    Data,
}

impl BackupRestoreScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Config => "config",
            Self::Users => "users",
            Self::Data => "data",
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("backup database apply failed: {0}")]
pub struct BackupApplyError(String);

pub async fn apply_restored_backup(
    app: &crate::AppState,
    restored: RestoredBackupJson,
    scope: BackupRestoreScope,
    operator_id: Option<&str>,
) -> Result<Result<Value, (http::StatusCode, Value)>, BackupApplyError> {
    let (json_bytes, authority) = restored.into_authenticated_parts();
    if authority.scope() != scope {
        return Err(BackupApplyError(format!(
            "authenticated {} backup cannot be applied to {} scope",
            authority.scope().as_str(),
            scope.as_str(),
        )));
    }
    let request_body = Bytes::from(json_bytes);
    let state = crate::api::admin_api::AdminAppState::new(app);
    let result = crate::api::admin_api::execute_admin_system_import_exclusively(app, async {
        match scope {
            BackupRestoreScope::Config => {
                state
                    .restore_admin_system_config_backup(&request_body, authority)
                    .await
            }
            BackupRestoreScope::Users => {
                state
                    .restore_admin_system_users_backup(&request_body, operator_id, authority)
                    .await
            }
            BackupRestoreScope::Data => {
                state
                    .restore_admin_system_data_backup(&request_body, operator_id, authority)
                    .await
            }
        }
    })
    .await
    .map_err(|error| {
        let message = match error {
            crate::api::admin_api::AdminSystemImportLockError::Conflict => {
                "another system import or restore is already running"
            }
            crate::api::admin_api::AdminSystemImportLockError::Unavailable => {
                "system import coordination is unavailable"
            }
            crate::api::admin_api::AdminSystemImportLockError::Lost => {
                "system import coordination lease was lost; restore was cancelled and may have partially applied changes"
            }
        };
        BackupApplyError(message.to_string())
    })?;
    result.map_err(|error| BackupApplyError(error.into_message()))
}

pub(crate) const S3_BACKUP_ENABLED_KEY: &str = "backup_s3_enabled";
pub(crate) const S3_BACKUP_LAST_SLOT_KEY: &str = "backup_s3_last_slot";

#[cfg(test)]
mod tests;
