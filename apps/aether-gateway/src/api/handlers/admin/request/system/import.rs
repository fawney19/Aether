//! Aggregate import coordinates configuration and user phases. Each phase
//! preflights destination state immediately before applying changes. Rollback
//! uses the shared per-invocation journal to avoid reverting unrelated rows.
use super::{AdminAppState, SystemExportMode, ADMIN_SYSTEM_DATA_EXPORT_VERSION};
use crate::api::handlers::admin::model::ADMIN_EXTERNAL_MODELS_PROXY_NODE_CONFIG_KEY;
use crate::GatewayError;
use aether_admin::system::{
    normalize_admin_system_config_key, AdminImportMergeMode, AdminSystemConfigImportCounter,
};
use aether_data_runtime::repository::auth_modules::StoredLdapModuleConfig;
use aether_data_runtime::repository::system::AdminSystemUsageAggregateImportSummary;
use aether_data_runtime::repository::wallet::StoredWalletSnapshot;
use axum::body::Bytes;
use axum::http;
use rollback::{aggregate_rollback_error, aggregate_rollback_http_error};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

const ADMIN_SYSTEM_USERS_RECOVERY_IMPORT_VERSION: (u32, u32) = (1, 5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SystemImportMode {
    InteractiveUpload,
    RecoveryBackup,
    /// Internal aggregate rollback. Credentials remain redacted, but operational active flags
    /// from the checkpoint are restored exactly like a recovery backup.
    RollbackCheckpoint,
    /// Internal aggregate rollback for a recovery backup. Unlike the interactive checkpoint,
    /// this mode carries the encrypted/decrypted credential fields needed to restore values that
    /// the failed recovery import may already have overwritten.
    RecoveryRollbackCheckpoint,
}

impl SystemImportMode {
    fn restores_credentials(self) -> bool {
        matches!(
            self,
            Self::RecoveryBackup | Self::RecoveryRollbackCheckpoint
        )
    }

    fn preserves_active_state(self) -> bool {
        matches!(
            self,
            Self::RecoveryBackup | Self::RollbackCheckpoint | Self::RecoveryRollbackCheckpoint
        )
    }

    fn is_rollback_checkpoint(self) -> bool {
        matches!(
            self,
            Self::RollbackCheckpoint | Self::RecoveryRollbackCheckpoint
        )
    }

    fn allows_audit_admin_restore(self) -> bool {
        matches!(
            self,
            Self::RecoveryBackup | Self::RecoveryRollbackCheckpoint
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ImportedApiKeyMaterial {
    key_hash: String,
    key_plaintext: Option<String>,
}

#[derive(Debug, Clone)]
struct ExistingWalletMutation {
    before: StoredWalletSnapshot,
    // `None` means the import observed an existing wallet but did not receive a
    // verifiable post-write snapshot. Rollback must report that as a failure
    // rather than guessing or applying an owner-blind overwrite.
    after: Option<StoredWalletSnapshot>,
}

#[derive(Debug, Clone)]
struct ExistingUserMutation {
    before_auth: aether_data_runtime::repository::users::StoredUserAuthRecord,
    after_auth: aether_data_runtime::repository::users::StoredUserAuthRecord,
    before_export: Option<aether_data_runtime::repository::users::StoredUserExportRow>,
    after_export: Option<aether_data_runtime::repository::users::StoredUserExportRow>,
    before_model_capability_settings: Option<Value>,
    after_model_capability_settings: Option<Value>,
    before_feature_settings: Option<Value>,
    after_feature_settings: Option<Value>,
    before_group_ids: Vec<String>,
    after_group_ids: Vec<String>,
}

#[derive(Debug, Clone)]
struct ExistingUserGroupMutation {
    before: aether_data_runtime::repository::users::StoredUserGroup,
    after: aether_data_runtime::repository::users::StoredUserGroup,
}

#[derive(Debug, Clone)]
struct ExistingApiKeyMutation {
    before: aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord,
    after: aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord,
}

/// Records rows created by one aggregate import invocation.  A post-failure full-table diff is
/// unsafe because ordinary admin mutations may run concurrently with the aggregate operation;
/// only these IDs are eligible for compensation.
#[derive(Debug, Default)]
struct AggregateMutationJournal {
    global_model_ids: BTreeSet<String>,
    provider_ids: BTreeSet<String>,
    provider_endpoint_ids: BTreeSet<(String, String)>,
    provider_key_ids: BTreeSet<(String, String)>,
    provider_model_ids: BTreeSet<(String, String)>,
    oauth_provider_types: BTreeSet<String>,
    system_config_keys: BTreeSet<String>,
    created_ldap_config: Option<StoredLdapModuleConfig>,
    user_group_ids: BTreeSet<String>,
    user_ids: BTreeSet<String>,
    user_wallet_snapshots: BTreeMap<(String, String), StoredWalletSnapshot>,
    api_key_wallet_snapshots: BTreeMap<(String, String), StoredWalletSnapshot>,
    existing_user_wallets: BTreeMap<(String, String), ExistingWalletMutation>,
    existing_api_key_wallets: BTreeMap<(String, String), ExistingWalletMutation>,
    existing_users: BTreeMap<String, ExistingUserMutation>,
    existing_user_groups: BTreeMap<String, ExistingUserGroupMutation>,
    existing_user_api_keys: BTreeMap<(String, String), ExistingApiKeyMutation>,
    existing_standalone_api_keys: BTreeMap<String, ExistingApiKeyMutation>,
    user_api_key_ids: BTreeSet<(String, String)>,
    standalone_api_key_ids: BTreeSet<String>,
}

fn invalid_request(detail: impl Into<String>) -> (http::StatusCode, Value) {
    (
        http::StatusCode::BAD_REQUEST,
        json!({ "detail": detail.into() }),
    )
}

fn normalize_imported_system_config_key(key: &str) -> String {
    let normalized = normalize_admin_system_config_key(key);
    if normalized.eq_ignore_ascii_case(ADMIN_EXTERNAL_MODELS_PROXY_NODE_CONFIG_KEY) {
        ADMIN_EXTERNAL_MODELS_PROXY_NODE_CONFIG_KEY.to_string()
    } else {
        normalized
    }
}

fn build_admin_system_data_import_part_body(
    root: &Map<String, Value>,
    field_name: &str,
    merge_mode: AdminImportMergeMode,
) -> Result<Bytes, (http::StatusCode, Value)> {
    let mut part = match root.get(field_name) {
        Some(Value::Object(map)) => map.clone(),
        Some(_) => return Err(invalid_request(format!("{field_name} 必须是对象"))),
        None => return Err(invalid_request(format!("{field_name} 为必填字段"))),
    };

    let merge_mode_value = serde_json::to_value(merge_mode)
        .map_err(|err| invalid_request(format!("merge_mode 序列化失败: {err}")))?;
    part.insert("merge_mode".to_string(), merge_mode_value);

    serde_json::to_vec(&Value::Object(part))
        .map(Bytes::from)
        .map_err(|err| invalid_request(format!("{field_name} 序列化失败: {err}")))
}

#[derive(Debug, Clone, Default, serde::Serialize)]
struct AdminSystemUsersImportStats {
    user_groups: AdminSystemConfigImportCounter,
    users: AdminSystemConfigImportCounter,
    api_keys: AdminSystemConfigImportCounter,
    standalone_keys: AdminSystemConfigImportCounter,
    #[serde(skip_serializing_if = "Option::is_none")]
    usage_aggregates: Option<AdminSystemUsageAggregateImportSummary>,
    errors: Vec<String>,
}

#[derive(Debug, Clone)]
struct ImportedWalletTarget {
    recharge_balance: f64,
    gift_balance: f64,
    limit_mode: String,
    currency: String,
    status: String,
    total_recharged: f64,
    total_consumed: f64,
    total_refunded: f64,
    total_adjusted: f64,
    updated_at_unix_secs: Option<u64>,
}

#[derive(Clone, Copy)]
enum WalletOwner<'a> {
    User(&'a str),
    ApiKey(&'a str),
}

macro_rules! invalid {
    ($expr:expr) => {
        match $expr {
            Ok(value) => value,
            Err(detail) => return Ok(Err(invalid_request(detail))),
        }
    };
}
macro_rules! routed {
    ($expr:expr) => {
        match $expr {
            Ok(value) => value,
            Err(err) => return Ok(Err(err)),
        }
    };
}

mod config_apply;
mod config_document;
mod config_preflight;
mod provider_config;
mod provider_keys;
mod provider_models;
mod rollback;
#[cfg(test)]
mod tests;
mod usage;
mod user_apply;
mod user_fields;
mod user_preflight;
mod wallet;

impl<'a> AdminAppState<'a> {
    pub(crate) async fn import_admin_system_data(
        &self,
        request_body: &Bytes,
        operator_id: Option<&str>,
    ) -> Result<Result<Value, (http::StatusCode, Value)>, GatewayError> {
        self.import_admin_system_data_with_mode(
            request_body,
            operator_id,
            SystemImportMode::InteractiveUpload,
        )
        .await
    }

    pub(crate) async fn restore_admin_system_data_backup(
        &self,
        request_body: &Bytes,
        operator_id: Option<&str>,
        _authority: crate::infrastructure::backup::executor::BackupRestoreAuthority,
    ) -> Result<Result<Value, (http::StatusCode, Value)>, GatewayError> {
        self.import_admin_system_data_with_mode(
            request_body,
            operator_id,
            SystemImportMode::RecoveryBackup,
        )
        .await
    }

    async fn import_admin_system_data_with_mode(
        &self,
        request_body: &Bytes,
        operator_id: Option<&str>,
        mode: SystemImportMode,
    ) -> Result<Result<Value, (http::StatusCode, Value)>, GatewayError> {
        if !self.has_global_model_data_reader()
            || !self.has_global_model_data_writer()
            || !self.has_provider_catalog_data_reader()
            || !self.has_provider_catalog_data_writer()
            || !self.has_auth_user_write_capability()
            || !self.has_auth_wallet_write_capability()
            || !self.has_auth_api_key_writer()
        {
            return Ok(Err((
                http::StatusCode::SERVICE_UNAVAILABLE,
                json!({ "detail": "Admin system data unavailable" }),
            )));
        }

        let root = match serde_json::from_slice::<Value>(request_body) {
            Ok(Value::Object(map)) => map,
            _ => return Ok(Err(invalid_request("请求数据验证失败"))),
        };

        let version = root
            .get("version")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| invalid_request("version 为必填字段"));
        let version = match version {
            Ok(value) => value,
            Err(err) => return Ok(Err(err)),
        };
        if version != ADMIN_SYSTEM_DATA_EXPORT_VERSION {
            return Ok(Err(invalid_request(format!(
                "不支持的聚合数据版本: {version}，支持的版本: {ADMIN_SYSTEM_DATA_EXPORT_VERSION}"
            ))));
        }

        let merge_mode = match serde_json::from_value::<AdminImportMergeMode>(
            root.get("merge_mode").cloned().unwrap_or(Value::Null),
        ) {
            Ok(value) => value,
            Err(_) => {
                return Ok(Err(invalid_request(
                    "merge_mode 仅支持 skip / overwrite / error",
                )))
            }
        };

        let config_body =
            match build_admin_system_data_import_part_body(&root, "config_data", merge_mode) {
                Ok(value) => value,
                Err(err) => return Ok(Err(err)),
            };
        let users_body =
            match build_admin_system_data_import_part_body(&root, "user_data", merge_mode) {
                Ok(value) => value,
                Err(err) => return Ok(Err(err)),
            };

        match self
            .prevalidate_admin_system_config_import(&config_body, mode)
            .await?
        {
            Ok(_) => {}
            Err(err) => return Ok(Err(err)),
        }
        match self
            .prevalidate_admin_system_users_import(&users_body, operator_id, mode)
            .await?
        {
            Ok(()) => {}
            Err(err) => return Ok(Err(err)),
        }

        // The config and users repositories are intentionally exposed as independent write
        // handles, so this aggregate operation cannot share a database transaction across all
        // supported drivers. Capture both sides immediately before the first write. Interactive
        // imports use a redacted checkpoint. Recovery restores are authorized to
        // hold a credential-bearing checkpoint briefly in memory; otherwise a failed restore
        // could not put an overwritten secret back. The import lock held by the route serializes
        // other aggregate imports while this checkpoint is being applied.
        let checkpoint_export_mode = if mode == SystemImportMode::RecoveryBackup {
            SystemExportMode::RecoveryBackup
        } else {
            SystemExportMode::RollbackCheckpoint
        };
        let rollback_mode = if mode == SystemImportMode::RecoveryBackup {
            SystemImportMode::RecoveryRollbackCheckpoint
        } else {
            SystemImportMode::RollbackCheckpoint
        };
        let config_checkpoint = self
            .build_admin_system_config_export_payload(checkpoint_export_mode)
            .await?;
        let users_checkpoint = self
            .build_admin_system_users_export_payload(checkpoint_export_mode)
            .await?;

        let mut mutation_journal = AggregateMutationJournal::default();
        let config_result = match self
            .import_admin_system_config_with_mode(&config_body, mode, Some(&mut mutation_journal))
            .await
        {
            Ok(Ok(payload)) => payload,
            Ok(Err(original)) => {
                match self
                    .rollback_aggregate_config(&config_checkpoint, rollback_mode, &mutation_journal)
                    .await
                {
                    Ok(()) => return Ok(Err(original)),
                    Err(rollback_error) => {
                        return Err(aggregate_rollback_http_error(
                            "配置阶段",
                            &original,
                            rollback_error,
                        ));
                    }
                }
            }
            Err(error) => {
                let original_error = error.clone();
                self.rollback_aggregate_config(
                    &config_checkpoint,
                    rollback_mode,
                    &mutation_journal,
                )
                .await
                .map_err(|rollback_error| {
                    aggregate_rollback_error("配置阶段", original_error, rollback_error)
                })?;
                return Err(error);
            }
        };

        let users_result = match self
            .import_admin_system_users_with_mode(
                &users_body,
                operator_id,
                mode,
                Some(&mut mutation_journal),
            )
            .await
        {
            Ok(Ok(payload)) => payload,
            Ok(Err(original)) => {
                match self
                    .rollback_aggregate_import(
                        &config_checkpoint,
                        &users_checkpoint,
                        operator_id,
                        rollback_mode,
                        &mutation_journal,
                    )
                    .await
                {
                    Ok(()) => return Ok(Err(original)),
                    Err(rollback_error) => {
                        return Err(aggregate_rollback_http_error(
                            "用户阶段",
                            &original,
                            rollback_error,
                        ));
                    }
                }
            }
            Err(error) => {
                let original_error = error.clone();
                self.rollback_aggregate_import(
                    &config_checkpoint,
                    &users_checkpoint,
                    operator_id,
                    rollback_mode,
                    &mutation_journal,
                )
                .await
                .map_err(|rollback_error| {
                    aggregate_rollback_error("用户阶段", original_error, rollback_error)
                })?;
                return Err(error);
            }
        };

        Ok(Ok(json!({
            "message": "聚合数据导入成功",
            "config": config_result,
            "users": users_result,
        })))
    }
}
