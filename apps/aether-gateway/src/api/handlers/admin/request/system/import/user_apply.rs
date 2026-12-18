//! Apply user, group and API key mutations and maintain their rollback journal.
use super::super::AdminAppState;
use super::usage::build_imported_user_usage_total_aggregates;
use super::user_fields::{
    build_imported_user_group_record, imported_api_key_id_for_mode, imported_api_key_tombstone,
    imported_existing_user_is_protected, imported_ip_rules_present, imported_object_field,
    imported_optional_bool, imported_optional_f64, imported_optional_i32,
    imported_optional_json_object, imported_optional_string, imported_optional_u64,
    imported_optional_value, imported_password_tombstone, imported_rfc3339_to_unix_secs,
    imported_user_list_policy_mode, imported_user_rate_limit_policy_mode,
    normalize_imported_system_user_role, normalize_imported_user_api_formats,
    normalize_imported_user_ip_rules, normalize_imported_user_string_list,
    resolve_imported_password_hash, resolve_imported_user_group_ids,
    validate_imported_system_users_export_version_for_mode, validate_rollback_user_source_id,
};
use super::wallet::normalize_imported_wallet_target;
use super::{
    invalid_request, AdminSystemUsersImportStats, AggregateMutationJournal, ExistingApiKeyMutation,
    ExistingUserGroupMutation, SystemImportMode,
};
use crate::api::handlers::admin::users::normalize_admin_feature_settings;
use crate::api::handlers::shared::seal_auth_api_key_secret;
use crate::GatewayError;
use aether_admin::system::AdminImportMergeMode;
use axum::body::Bytes;
use axum::http;
use serde_json::{json, Value};
use std::collections::BTreeMap;

impl<'a> AdminAppState<'a> {
    pub(crate) async fn import_admin_system_users(
        &self,
        request_body: &Bytes,
        operator_id: Option<&str>,
    ) -> Result<Result<Value, (http::StatusCode, Value)>, GatewayError> {
        let mut mutation_journal = AggregateMutationJournal::default();
        let result = self
            .import_admin_system_users_with_mode(
                request_body,
                operator_id,
                SystemImportMode::InteractiveUpload,
                Some(&mut mutation_journal),
            )
            .await;
        self.finish_standalone_users_import(result, &mutation_journal)
            .await
    }

    pub(crate) async fn restore_admin_system_users_backup(
        &self,
        request_body: &Bytes,
        operator_id: Option<&str>,
        _authority: crate::infrastructure::backup::executor::BackupRestoreAuthority,
    ) -> Result<Result<Value, (http::StatusCode, Value)>, GatewayError> {
        let mut mutation_journal = AggregateMutationJournal::default();
        let result = self
            .import_admin_system_users_with_mode(
                request_body,
                operator_id,
                SystemImportMode::RecoveryBackup,
                Some(&mut mutation_journal),
            )
            .await;
        self.finish_standalone_users_import(result, &mutation_journal)
            .await
    }

    pub(super) async fn import_admin_system_users_with_mode(
        &self,
        request_body: &Bytes,
        operator_id: Option<&str>,
        mode: SystemImportMode,
        mut mutation_journal: Option<&mut AggregateMutationJournal>,
    ) -> Result<Result<Value, (http::StatusCode, Value)>, GatewayError> {
        if !self.has_auth_user_write_capability()
            || !self.has_auth_wallet_write_capability()
            || !self.has_auth_api_key_writer()
        {
            return Ok(Err((
                http::StatusCode::SERVICE_UNAVAILABLE,
                json!({ "detail": "Admin system data unavailable" }),
            )));
        }
        match self
            .prevalidate_admin_system_users_import(request_body, operator_id, mode)
            .await?
        {
            Ok(()) => {}
            Err(err) => return Ok(Err(err)),
        }
        let root = match serde_json::from_slice::<Value>(request_body) {
            Ok(Value::Object(map)) => map,
            _ => return Ok(Err(invalid_request("请求数据验证失败"))),
        };
        let merge_mode = match serde_json::from_value::<AdminImportMergeMode>(
            root.get("merge_mode").cloned().unwrap_or(Value::Null),
        ) {
            Ok(value) => value,
            Err(_) => {
                return Ok(Err(invalid_request(
                    "merge_mode 仅支持 skip / overwrite / error",
                )));
            }
        };
        let empty = Vec::new();
        let users = match root.get("users") {
            Some(Value::Array(items)) => items,
            Some(_) => return Ok(Err(invalid_request("users 必须是数组"))),
            None => &empty,
        };
        let standalone_keys = match root.get("standalone_keys") {
            Some(Value::Array(items)) => items,
            Some(_) => return Ok(Err(invalid_request("standalone_keys 必须是数组"))),
            None => &empty,
        };
        let imported_user_groups = match root.get("user_groups") {
            Some(Value::Array(items)) => items,
            Some(_) => return Ok(Err(invalid_request("user_groups 必须是数组"))),
            None => &empty,
        };
        let standalone_owner_id = match operator_id {
            Some(candidate) => match self.find_user_auth_by_id(candidate).await? {
                Some(user) if crate::identity::roles::is_full_admin_role(&user.role) => {
                    Some(user.id)
                }
                _ => None,
            },
            None => None,
        };

        macro_rules! invalid_value {
            ($expr:expr) => {
                match $expr {
                    Ok(value) => value,
                    Err(detail) => return Ok(Err(invalid_request(detail))),
                }
            };
        }

        // Repository write helpers return `None` when the corresponding writer is unavailable
        // or the target row disappeared. Treat that as a failed import step so the caller's
        // mutation journal can compensate newly-created rows instead of returning a half-imported
        // success.
        macro_rules! require_persisted {
            ($expr:expr) => {
                match $expr {
                    Some(value) => value,
                    None => {
                        return Ok(Err((
                            http::StatusCode::SERVICE_UNAVAILABLE,
                            json!({ "detail": "Admin system data unavailable" }),
                        )))
                    }
                }
            };
        }

        let users_export_version = invalid_value!(
            validate_imported_system_users_export_version_for_mode(root.get("version"), mode)
        );

        let supplemental_user_usage_aggregates = if mode.is_rollback_checkpoint() {
            // Rollback checkpoints must not mutate runtime usage state. In particular, do not
            // synthesize daily rows from the denormalized counters on the user records.
            Vec::new()
        } else {
            invalid_value!(build_imported_user_usage_total_aggregates(
                users,
                root.get("exported_at")
            ))
        };
        let mut stats = AdminSystemUsersImportStats::default();
        let mut imported_user_id_map = BTreeMap::<String, String>::new();
        let mut imported_api_key_id_map = BTreeMap::<String, String>::new();
        let default_group_id = self.effective_default_user_group_id().await?;
        let existing_groups = self.list_user_groups().await?;
        let mut groups_by_name = existing_groups
            .into_iter()
            .map(|group| {
                (
                    aether_data_runtime::repository::users::normalize_user_group_name(&group.name)
                        .to_ascii_lowercase(),
                    group,
                )
            })
            .collect::<BTreeMap<_, _>>();
        let mut imported_group_id_map = BTreeMap::<String, String>::new();
        let mut imported_group_name_map = BTreeMap::<String, String>::new();

        for (index, raw_group) in imported_user_groups.iter().enumerate() {
            let group = match imported_object_field(raw_group, &format!("user_groups[{index}]")) {
                Ok(value) => value,
                Err(detail) => return Ok(Err(invalid_request(detail))),
            };
            let (export_id, normalized_name, record) = invalid_value!(
                build_imported_user_group_record(group, &format!("user_groups[{index}]"))
            );
            if default_group_id
                .as_deref()
                .is_some_and(|group_id| export_id.as_deref() == Some(group_id))
                || normalized_name == "default"
            {
                if let Some(default_group_id) = default_group_id.as_ref() {
                    if let Some(export_id) = export_id {
                        imported_group_id_map.insert(export_id, default_group_id.clone());
                    }
                    imported_group_name_map.insert(normalized_name, default_group_id.clone());
                }
                stats.user_groups.skipped += 1;
                continue;
            }
            let existing_by_id = mode
                .is_rollback_checkpoint()
                .then(|| {
                    export_id.as_deref().and_then(|export_id| {
                        groups_by_name
                            .values()
                            .find(|group| group.id == export_id)
                            .cloned()
                    })
                })
                .flatten();
            if mode.is_rollback_checkpoint() && export_id.is_some() && existing_by_id.is_none() {
                return Ok(Err(invalid_request(format!(
                    "回滚检查点用户组 '{}' 不存在；拒绝按名称匹配",
                    export_id.as_deref().unwrap_or_default()
                ))));
            }
            if let Some(existing) =
                existing_by_id.or_else(|| groups_by_name.get(&normalized_name).cloned())
            {
                if let Some(export_id) = export_id {
                    imported_group_id_map.insert(export_id, existing.id.clone());
                }
                imported_group_name_map.insert(normalized_name.clone(), existing.id.clone());
                match merge_mode {
                    AdminImportMergeMode::Skip => {
                        stats.user_groups.skipped += 1;
                    }
                    AdminImportMergeMode::Error => {
                        return Ok(Err(invalid_request(format!(
                            "用户组 '{}' 已存在",
                            existing.name
                        ))));
                    }
                    AdminImportMergeMode::Overwrite => {
                        if let Some(journal) = mutation_journal.as_deref_mut() {
                            journal
                                .existing_user_groups
                                .entry(existing.id.clone())
                                .or_insert_with(|| ExistingUserGroupMutation {
                                    before: existing.clone(),
                                    after: existing.clone(),
                                });
                        }
                        let Some(updated) = self.update_user_group(&existing.id, record).await?
                        else {
                            return Ok(Err((
                                http::StatusCode::SERVICE_UNAVAILABLE,
                                json!({ "detail": "Admin system data unavailable" }),
                            )));
                        };
                        if let Some(journal) = mutation_journal.as_deref_mut() {
                            if let Some(mutation) =
                                journal.existing_user_groups.get_mut(&existing.id)
                            {
                                mutation.after = updated.clone();
                            }
                        }
                        groups_by_name.retain(|_, group| group.id != existing.id);
                        groups_by_name.insert(normalized_name, updated);
                        stats.user_groups.updated += 1;
                    }
                }
                continue;
            }

            let Some(created) = self.create_user_group(record).await? else {
                return Ok(Err((
                    http::StatusCode::SERVICE_UNAVAILABLE,
                    json!({ "detail": "Admin system data unavailable" }),
                )));
            };
            if let Some(journal) = mutation_journal.as_deref_mut() {
                journal.user_group_ids.insert(created.id.clone());
            }
            if let Some(export_id) = export_id {
                imported_group_id_map.insert(export_id, created.id.clone());
            }
            imported_group_name_map.insert(normalized_name.clone(), created.id.clone());
            groups_by_name.insert(normalized_name, created);
            stats.user_groups.created += 1;
        }

        for (index, raw_user) in users.iter().enumerate() {
            let user = match imported_object_field(raw_user, &format!("users[{index}]")) {
                Ok(value) => value,
                Err(detail) => return Ok(Err(invalid_request(detail))),
            };
            let source_user_id = invalid_value!(imported_optional_string(user.get("id")));
            invalid_value!(validate_rollback_user_source_id(
                mode,
                source_user_id.as_deref(),
            ));
            let Some(role) =
                invalid_value!(normalize_imported_system_user_role(user.get("role"), mode,))
            else {
                let skipped_email = invalid_value!(imported_optional_string(user.get("email")));
                let skipped_username =
                    invalid_value!(imported_optional_string(user.get("username")));
                stats.users.skipped += 1;
                stats.errors.push(format!(
                    "跳过受保护的管理员用户: {}",
                    skipped_email
                        .or(skipped_username)
                        .unwrap_or_else(|| format!("users[{index}]"))
                ));
                continue;
            };

            let email = invalid_value!(imported_optional_string(user.get("email")))
                .map(|value| value.to_ascii_lowercase());
            let email_verified =
                invalid_value!(imported_optional_bool(user.get("email_verified"))).unwrap_or(true);
            let username = invalid_value!(imported_optional_string(user.get("username")))
                .or_else(|| {
                    email.as_ref().map(|value| {
                        value
                            .split('@')
                            .next()
                            .unwrap_or(value.as_str())
                            .to_string()
                    })
                })
                .unwrap_or_else(|| format!("imported-user-{index}"));
            let password_hash = invalid_value!(resolve_imported_password_hash(
                user,
                users_export_version,
                mode,
            ));
            let allowed_providers = invalid_value!(normalize_imported_user_string_list(
                user,
                "allowed_providers"
            ));
            let allowed_api_formats = invalid_value!(normalize_imported_user_api_formats(
                user,
                "allowed_api_formats"
            ));
            let allowed_models =
                invalid_value!(normalize_imported_user_string_list(user, "allowed_models"));
            let rate_limit =
                invalid_value!(imported_optional_i32(user.get("rate_limit"), "rate_limit"));
            let allowed_providers_mode = invalid_value!(imported_user_list_policy_mode(
                user,
                "allowed_providers_mode",
                "allowed_providers",
                &allowed_providers,
            ));
            let allowed_api_formats_mode = invalid_value!(imported_user_list_policy_mode(
                user,
                "allowed_api_formats_mode",
                "allowed_api_formats",
                &allowed_api_formats,
            ));
            let allowed_models_mode = invalid_value!(imported_user_list_policy_mode(
                user,
                "allowed_models_mode",
                "allowed_models",
                &allowed_models,
            ));
            let rate_limit_mode = invalid_value!(imported_user_rate_limit_policy_mode(
                user,
                "rate_limit_mode",
                "rate_limit",
                rate_limit,
            ));
            let imported_user_group_ids = invalid_value!(resolve_imported_user_group_ids(
                user,
                &imported_group_id_map,
                &imported_group_name_map,
                &groups_by_name,
            ));
            let group_ids = if user.contains_key("group_ids") || user.contains_key("group_names") {
                let group_ids = self
                    .include_default_user_group_ids(&imported_user_group_ids)
                    .await?;
                if !group_ids.is_empty() {
                    let existing_groups = self.list_user_groups_by_ids(&group_ids).await?;
                    if existing_groups.len() != group_ids.len() {
                        return Ok(Err(invalid_request(format!(
                            "用户 '{}' 的用户组不存在",
                            email.clone().unwrap_or(username.clone())
                        ))));
                    }
                }
                Some(group_ids)
            } else {
                None
            };
            let is_active =
                invalid_value!(imported_optional_bool(user.get("is_active"))).unwrap_or(true);
            let model_capability_settings = invalid_value!(imported_optional_json_object(
                user.get("model_capability_settings"),
                "model_capability_settings"
            ));
            let feature_settings = invalid_value!(imported_optional_json_object(
                user.get("feature_settings"),
                "feature_settings"
            )
            .and_then(normalize_admin_feature_settings));
            let wallet_payload = match user.get("wallet") {
                Some(Value::Object(map)) => Some(map),
                Some(Value::Null) | None => None,
                Some(_) => return Ok(Err(invalid_request("wallet 必须是对象"))),
            };
            let wallet_target = match wallet_payload {
                Some(wallet) => Some(invalid_value!(normalize_imported_wallet_target(
                    Some(wallet),
                    false,
                ))),
                None => None,
            };

            // Checkpoint IDs are the only safe identity during compensation. Email and username
            // are mutable fields and may have been changed by the failed import itself. Refuse to
            // guess if the stable row disappeared instead of overwriting an unrelated account.
            let existing_user = if mode.is_rollback_checkpoint() {
                let source_user_id = source_user_id.as_deref().unwrap_or_default();
                let existing = self.find_user_auth_by_id(source_user_id).await?;
                if existing.is_none() {
                    return Ok(Err(invalid_request(format!(
                        "回滚检查点用户 '{source_user_id}' 不存在；拒绝按 email/username 匹配"
                    ))));
                }
                existing
            } else {
                let mut existing = if let Some(email) = email.as_deref() {
                    self.find_user_auth_by_identifier(email).await?
                } else {
                    None
                };
                if existing.is_none() {
                    existing = self.find_user_auth_by_identifier(&username).await?;
                }
                existing
            };

            let user_id = if let Some(existing) = existing_user {
                if imported_existing_user_is_protected(&existing.role, mode) {
                    stats.users.skipped += 1;
                    stats.errors.push(format!(
                        "跳过受保护的管理员用户记录: {}",
                        email.clone().unwrap_or(username.clone())
                    ));
                    continue;
                }
                match merge_mode {
                    AdminImportMergeMode::Skip => {
                        stats.users.skipped += 1;
                        continue;
                    }
                    AdminImportMergeMode::Error => {
                        return Ok(Err(invalid_request(format!(
                            "用户 '{}' 已存在",
                            email.clone().unwrap_or(username.clone())
                        ))));
                    }
                    AdminImportMergeMode::Overwrite => {
                        if let Some(journal) = mutation_journal.as_deref_mut() {
                            self.capture_existing_user_mutation(journal, &existing)
                                .await?;
                        }
                        if let Some(email) = email.as_deref() {
                            if self
                                .is_other_user_auth_email_taken(email, &existing.id)
                                .await?
                            {
                                return Ok(Err(invalid_request(format!("邮箱已存在: {email}"))));
                            }
                        }
                        if self
                            .is_other_user_auth_username_taken(&username, &existing.id)
                            .await?
                        {
                            return Ok(Err(invalid_request(format!("用户名已存在: {username}"))));
                        }
                        let email_present = email.is_some() || mode.is_rollback_checkpoint();
                        let email_verified_update = if mode.is_rollback_checkpoint() {
                            user.contains_key("email_verified")
                                .then_some(email_verified)
                        } else {
                            email.as_deref().and_then(|email| {
                                existing
                                    .email
                                    .as_deref()
                                    .is_none_or(|current| {
                                        !current.trim().eq_ignore_ascii_case(email.trim())
                                    })
                                    .then_some(email_verified)
                            })
                        };
                        let updated_profile = self
                            .update_local_auth_user_profile(
                                &existing.id,
                                email_present,
                                email.clone(),
                                email_verified_update,
                                Some(username.clone()),
                            )
                            .await?;
                        if updated_profile.is_none() {
                            return Ok(Err((
                                http::StatusCode::SERVICE_UNAVAILABLE,
                                json!({ "detail": "Admin system data unavailable" }),
                            )));
                        }
                        self.refresh_existing_user_mutation(
                            mutation_journal.as_deref_mut(),
                            &existing.id,
                        )
                        .await?;
                        if let Some(password_hash) =
                            password_hash.as_deref().filter(|value| !value.is_empty())
                        {
                            let updated_password = self
                                .reset_local_auth_user_password_and_revoke_sessions(
                                    &existing.id,
                                    password_hash.to_string(),
                                    chrono::Utc::now(),
                                )
                                .await?;
                            if !updated_password {
                                return Ok(Err((
                                    http::StatusCode::SERVICE_UNAVAILABLE,
                                    json!({ "detail": "Admin system data unavailable" }),
                                )));
                            }
                            self.refresh_existing_user_mutation(
                                mutation_journal.as_deref_mut(),
                                &existing.id,
                            )
                            .await?;
                        }
                        let updated_admin_fields = self
                            .update_local_auth_user_admin_fields(
                                &existing.id,
                                Some(role.clone()),
                                user.contains_key("allowed_providers"),
                                allowed_providers.clone(),
                                user.contains_key("allowed_api_formats"),
                                allowed_api_formats.clone(),
                                user.contains_key("allowed_models"),
                                allowed_models.clone(),
                                user.contains_key("rate_limit"),
                                rate_limit,
                                Some(is_active),
                            )
                            .await?;
                        if updated_admin_fields.is_none() {
                            return Ok(Err((
                                http::StatusCode::SERVICE_UNAVAILABLE,
                                json!({ "detail": "Admin system data unavailable" }),
                            )));
                        }
                        self.refresh_existing_user_mutation(
                            mutation_journal.as_deref_mut(),
                            &existing.id,
                        )
                        .await?;
                        if user.contains_key("email_verified") {
                            stats.errors.push(format!(
                                "用户 '{}' 的 email_verified 当前不会覆盖已有值",
                                email.clone().unwrap_or(username.clone())
                            ));
                        }
                        if user.contains_key("model_capability_settings") {
                            let updated = self
                                .update_user_model_capability_settings(
                                    &existing.id,
                                    model_capability_settings.clone(),
                                )
                                .await?;
                            if model_capability_settings.is_some() && updated.is_none() {
                                return Ok(Err((
                                    http::StatusCode::SERVICE_UNAVAILABLE,
                                    json!({ "detail": "Admin system data unavailable" }),
                                )));
                            }
                            self.refresh_existing_user_mutation(
                                mutation_journal.as_deref_mut(),
                                &existing.id,
                            )
                            .await?;
                        }
                        if user.contains_key("feature_settings") {
                            let updated = self
                                .update_user_feature_settings(
                                    &existing.id,
                                    feature_settings.clone(),
                                )
                                .await?;
                            if feature_settings.is_some() && updated.is_none() {
                                return Ok(Err((
                                    http::StatusCode::SERVICE_UNAVAILABLE,
                                    json!({ "detail": "Admin system data unavailable" }),
                                )));
                            }
                            self.refresh_existing_user_mutation(
                                mutation_journal.as_deref_mut(),
                                &existing.id,
                            )
                            .await?;
                        }
                        if allowed_providers_mode.is_some()
                            || allowed_api_formats_mode.is_some()
                            || allowed_models_mode.is_some()
                            || rate_limit_mode.is_some()
                        {
                            let updated_policy_modes = self
                                .update_local_auth_user_policy_modes(
                                    &existing.id,
                                    allowed_providers_mode.clone(),
                                    allowed_api_formats_mode.clone(),
                                    allowed_models_mode.clone(),
                                    rate_limit_mode.clone(),
                                )
                                .await?;
                            if updated_policy_modes.is_none() {
                                return Ok(Err((
                                    http::StatusCode::SERVICE_UNAVAILABLE,
                                    json!({ "detail": "Admin system data unavailable" }),
                                )));
                            }
                            self.refresh_existing_user_mutation(
                                mutation_journal.as_deref_mut(),
                                &existing.id,
                            )
                            .await?;
                        }
                        if let Some(group_ids) = group_ids.as_ref() {
                            let persisted_groups = self
                                .replace_user_groups_for_user(&existing.id, group_ids)
                                .await?;
                            if persisted_groups.len() != group_ids.len() {
                                return Ok(Err(invalid_request(format!(
                                    "用户 '{}' 的用户组未能完整写入",
                                    email.clone().unwrap_or(username.clone())
                                ))));
                            }
                            self.refresh_existing_user_mutation(
                                mutation_journal.as_deref_mut(),
                                &existing.id,
                            )
                            .await?;
                        }
                        if let Some(wallet_target) = wallet_target.as_ref() {
                            self.sync_imported_user_wallet(
                                &existing.id,
                                wallet_target,
                                &email.clone().unwrap_or(username.clone()),
                                mutation_journal.as_deref_mut(),
                            )
                            .await?;
                        }
                        stats.users.updated += 1;
                        existing.id
                    }
                }
            } else {
                let created = self
                    .create_local_auth_user_with_settings(
                        email.clone(),
                        email_verified,
                        username.clone(),
                        password_hash.unwrap_or_else(imported_password_tombstone),
                        role.clone(),
                        allowed_providers.clone(),
                        allowed_api_formats.clone(),
                        allowed_models.clone(),
                        rate_limit,
                    )
                    .await?;
                let Some(created) = created else {
                    return Ok(Err((
                        http::StatusCode::SERVICE_UNAVAILABLE,
                        json!({ "detail": "Admin system data unavailable" }),
                    )));
                };
                if let Some(journal) = mutation_journal.as_deref_mut() {
                    journal.user_ids.insert(created.id.clone());
                }
                if user.contains_key("model_capability_settings") {
                    let updated = self
                        .update_user_model_capability_settings(
                            &created.id,
                            model_capability_settings.clone(),
                        )
                        .await?;
                    if model_capability_settings.is_some() && updated.is_none() {
                        return Ok(Err((
                            http::StatusCode::SERVICE_UNAVAILABLE,
                            json!({ "detail": "Admin system data unavailable" }),
                        )));
                    }
                }
                if user.contains_key("feature_settings") {
                    let updated = self
                        .update_user_feature_settings(&created.id, feature_settings.clone())
                        .await?;
                    if feature_settings.is_some() && updated.is_none() {
                        return Ok(Err((
                            http::StatusCode::SERVICE_UNAVAILABLE,
                            json!({ "detail": "Admin system data unavailable" }),
                        )));
                    }
                }
                let created = if allowed_providers_mode.is_some()
                    || allowed_api_formats_mode.is_some()
                    || allowed_models_mode.is_some()
                    || rate_limit_mode.is_some()
                {
                    let Some(updated_policy_modes) = self
                        .update_local_auth_user_policy_modes(
                            &created.id,
                            allowed_providers_mode.clone(),
                            allowed_api_formats_mode.clone(),
                            allowed_models_mode.clone(),
                            rate_limit_mode.clone(),
                        )
                        .await?
                    else {
                        return Ok(Err((
                            http::StatusCode::SERVICE_UNAVAILABLE,
                            json!({ "detail": "Admin system data unavailable" }),
                        )));
                    };
                    updated_policy_modes
                } else {
                    created
                };
                if let Some(group_ids) = group_ids.as_ref() {
                    let persisted_groups = self
                        .replace_user_groups_for_user(&created.id, group_ids)
                        .await?;
                    if persisted_groups.len() != group_ids.len() {
                        return Ok(Err(invalid_request(format!(
                            "用户 '{}' 的用户组未能完整写入",
                            email.clone().unwrap_or(username.clone())
                        ))));
                    }
                }
                if let Some(wallet_target) = wallet_target.as_ref() {
                    self.sync_imported_user_wallet(
                        &created.id,
                        wallet_target,
                        &email.clone().unwrap_or(username.clone()),
                        mutation_journal.as_deref_mut(),
                    )
                    .await?;
                }
                stats.users.created += 1;
                created.id
            };
            if let Some(source_user_id) = source_user_id {
                imported_user_id_map.insert(source_user_id, user_id.clone());
            }

            let existing_api_keys = self
                .list_auth_api_key_export_records_by_user_ids(std::slice::from_ref(&user_id))
                .await?
                .into_iter()
                .filter(|record| !record.is_standalone)
                .collect::<Vec<_>>();
            let imported_api_keys = match user.get("api_keys") {
                Some(Value::Array(items)) => items,
                Some(_) => return Ok(Err(invalid_request("api_keys 必须是数组"))),
                None => &empty,
            };
            let mut existing_api_keys_by_hash = BTreeMap::new();
            for record in existing_api_keys {
                let api_key_id = record.api_key_id.clone();
                existing_api_keys_by_hash.insert(record.key_hash.clone(), record.clone());
                if mode.is_rollback_checkpoint() {
                    existing_api_keys_by_hash
                        .entry(imported_api_key_tombstone(&api_key_id))
                        .or_insert(record);
                }
            }

            for (key_index, raw_key) in imported_api_keys.iter().enumerate() {
                let key = match imported_object_field(
                    raw_key,
                    &format!("users[{index}].api_keys[{key_index}]"),
                ) {
                    Ok(value) => value,
                    Err(detail) => return Ok(Err(invalid_request(detail))),
                };
                let Some(key_material) = invalid_value!(self
                    .resolve_imported_system_user_api_key_material(
                        key,
                        users_export_version,
                        mode,
                    ))
                else {
                    stats.api_keys.skipped += 1;
                    stats.errors.push(format!(
                        "跳过无效 API Key: 用户 '{}'",
                        email.clone().unwrap_or(username.clone())
                    ));
                    continue;
                };
                let key_hash = key_material.key_hash;
                let key_plaintext = key_material.key_plaintext;
                let source_api_key_id =
                    invalid_value!(imported_optional_string(key.get("api_key_id")));
                let name = invalid_value!(imported_optional_string(key.get("name")));
                let allowed_providers = invalid_value!(normalize_imported_user_string_list(
                    key,
                    "allowed_providers"
                ));
                let allowed_api_formats = invalid_value!(normalize_imported_user_api_formats(
                    key,
                    "allowed_api_formats"
                ));
                let allowed_models =
                    invalid_value!(normalize_imported_user_string_list(key, "allowed_models"));
                let ip_rules = invalid_value!(normalize_imported_user_ip_rules(key));
                let imported_rate_limit =
                    invalid_value!(imported_optional_i32(key.get("rate_limit"), "rate_limit"));
                // Legacy uploads historically normalize an omitted rate limit to zero. Rollback
                // checkpoints instead preserve the nullable database value exactly.
                let rate_limit = imported_rate_limit.unwrap_or(0);
                let rate_limit_value = if mode.is_rollback_checkpoint() {
                    imported_rate_limit
                } else {
                    Some(rate_limit)
                };
                let concurrent_limit = invalid_value!(imported_optional_i32(
                    key.get("concurrent_limit"),
                    "concurrent_limit"
                ));
                if concurrent_limit.is_some_and(|value| value < 0) {
                    return Ok(Err(invalid_request("concurrent_limit 必须是非负整数")));
                }
                let force_capabilities = imported_optional_value(key.get("force_capabilities"));
                let is_active =
                    invalid_value!(imported_optional_bool(key.get("is_active"))).unwrap_or(false);
                let expires_at_unix_secs = invalid_value!(imported_rfc3339_to_unix_secs(
                    key.get("expires_at"),
                    "expires_at"
                ));
                let auto_delete_on_expiry =
                    invalid_value!(imported_optional_bool(key.get("auto_delete_on_expiry")))
                        .unwrap_or(false);
                let imported_total_requests = invalid_value!(imported_optional_u64(
                    key.get("total_requests"),
                    "total_requests"
                ));
                let total_requests = imported_total_requests.unwrap_or(0);
                let imported_total_tokens = invalid_value!(imported_optional_u64(
                    key.get("total_tokens"),
                    "total_tokens"
                ));
                let total_tokens = imported_total_tokens.unwrap_or(0);
                let imported_total_cost_usd = invalid_value!(imported_optional_f64(
                    key.get("total_cost_usd"),
                    "total_cost_usd"
                ));
                let total_cost_usd = imported_total_cost_usd.unwrap_or(0.0);
                let feature_settings = invalid_value!(imported_optional_json_object(
                    key.get("feature_settings"),
                    "feature_settings"
                )
                .and_then(normalize_admin_feature_settings));

                if let Some(existing_key) = existing_api_keys_by_hash.get(&key_hash).cloned() {
                    match merge_mode {
                        AdminImportMergeMode::Skip => {
                            stats.api_keys.skipped += 1;
                        }
                        AdminImportMergeMode::Error => {
                            return Ok(Err(invalid_request(format!(
                                "用户 '{}' 的 API Key 已存在",
                                email.clone().unwrap_or(username.clone())
                            ))));
                        }
                        AdminImportMergeMode::Overwrite => {
                            let key_encrypted = invalid_value!(self
                                .seal_imported_auth_api_key_secret(
                                    key_plaintext.as_deref(),
                                    &user_id,
                                    &existing_key.api_key_id,
                                    &key_hash,
                                    false,
                                ));
                            if let Some(journal) = mutation_journal.as_deref_mut() {
                                let key = (user_id.clone(), existing_key.api_key_id.clone());
                                journal
                                    .existing_user_api_keys
                                    .entry(key)
                                    .or_insert_with(|| ExistingApiKeyMutation {
                                        before: existing_key.clone(),
                                        after: existing_key.clone(),
                                    });
                            }
                            let updated = self
                                .update_user_api_key_basic(
                                    aether_data_runtime::repository::auth::UpdateUserApiKeyBasicRecord {
                                        user_id: user_id.clone(),
                                        api_key_id: existing_key.api_key_id.clone(),
                                        key_encrypted: key_encrypted.clone(),
                                        key_encrypted_present: key_encrypted.is_some()
                                            || mode == SystemImportMode::RecoveryRollbackCheckpoint,
                                        name: name.clone(),
                                        name_present: name.is_some()
                                            || mode.is_rollback_checkpoint(),
                                        rate_limit: rate_limit_value,
                                        rate_limit_present: true,
                                        concurrent_limit: if key.contains_key("concurrent_limit")
                                            || mode.is_rollback_checkpoint()
                                        {
                                            concurrent_limit
                                        } else {
                                            None
                                        },
                                        concurrent_limit_present: key
                                            .contains_key("concurrent_limit")
                                            || mode.is_rollback_checkpoint(),
                                        ip_rules: imported_ip_rules_present(key)
                                            .then(|| ip_rules.clone()),
                                        feature_settings: key
                                            .contains_key("feature_settings")
                                            .then(|| feature_settings.clone()),
                                        routing_group_selection: None,
                                    },
                                )
                                .await?;
                            if updated.is_none() {
                                return Ok(Err((
                                    http::StatusCode::SERVICE_UNAVAILABLE,
                                    json!({ "detail": "Admin system data unavailable" }),
                                )));
                            }
                            self.refresh_existing_api_key_mutation(
                                mutation_journal.as_deref_mut(),
                                Some(&user_id),
                                &existing_key.api_key_id,
                                false,
                            )
                            .await?;
                            let _ = require_persisted!(
                                self.set_user_api_key_allowed_providers(
                                    &user_id,
                                    &existing_key.api_key_id,
                                    allowed_providers.clone(),
                                )
                                .await?
                            );
                            self.refresh_existing_api_key_mutation(
                                mutation_journal.as_deref_mut(),
                                Some(&user_id),
                                &existing_key.api_key_id,
                                false,
                            )
                            .await?;
                            let _ = require_persisted!(
                                self.set_user_api_key_force_capabilities(
                                    &user_id,
                                    &existing_key.api_key_id,
                                    force_capabilities.clone(),
                                )
                                .await?
                            );
                            self.refresh_existing_api_key_mutation(
                                mutation_journal.as_deref_mut(),
                                Some(&user_id),
                                &existing_key.api_key_id,
                                false,
                            )
                            .await?;
                            let _ = require_persisted!(
                                self.set_user_api_key_active(
                                    &user_id,
                                    &existing_key.api_key_id,
                                    mode.preserves_active_state() && is_active,
                                )
                                .await?
                            );
                            self.refresh_existing_api_key_mutation(
                                mutation_journal.as_deref_mut(),
                                Some(&user_id),
                                &existing_key.api_key_id,
                                false,
                            )
                            .await?;
                            if imported_total_requests.is_some()
                                || imported_total_tokens.is_some()
                                || imported_total_cost_usd.is_some()
                            {
                                let updated_usage = self
                                    .set_api_key_usage_totals(
                                        &existing_key.api_key_id,
                                        imported_total_requests
                                            .unwrap_or(existing_key.total_requests),
                                        imported_total_tokens.unwrap_or(existing_key.total_tokens),
                                        imported_total_cost_usd
                                            .unwrap_or(existing_key.total_cost_usd),
                                    )
                                    .await?;
                                if updated_usage.is_none() {
                                    return Ok(Err((
                                        http::StatusCode::SERVICE_UNAVAILABLE,
                                        json!({ "detail": "Admin system data unavailable" }),
                                    )));
                                }
                                self.refresh_existing_api_key_mutation(
                                    mutation_journal.as_deref_mut(),
                                    Some(&user_id),
                                    &existing_key.api_key_id,
                                    false,
                                )
                                .await?;
                            }
                            if key.contains_key("allowed_api_formats")
                                || key.contains_key("allowed_models")
                                || key.contains_key("expires_at")
                                || key.contains_key("auto_delete_on_expiry")
                            {
                                stats.errors.push(format!(
                                    "用户 '{}' 的现有 API Key 仅覆盖基础字段；高级导入字段保持原值",
                                    email.clone().unwrap_or(username.clone())
                                ));
                            }
                            stats.api_keys.updated += 1;
                            if let Some(source_api_key_id) = source_api_key_id.clone() {
                                imported_api_key_id_map
                                    .insert(source_api_key_id, existing_key.api_key_id.clone());
                            }
                        }
                    }
                    continue;
                }

                let api_key_id = imported_api_key_id_for_mode(source_api_key_id.as_deref(), mode);
                let key_encrypted = invalid_value!(self.seal_imported_auth_api_key_secret(
                    key_plaintext.as_deref(),
                    &user_id,
                    &api_key_id,
                    &key_hash,
                    false,
                ));
                let created = self
                    .create_user_api_key(
                        aether_data_runtime::repository::auth::CreateUserApiKeyRecord {
                            user_id: user_id.clone(),
                            // Preserve a checkpoint API-key ID when a missing row must be recreated;
                            // ordinary imports continue to receive fresh IDs.
                            api_key_id,
                            key_hash: key_hash.clone(),
                            key_encrypted,
                            name,
                            allowed_providers,
                            allowed_api_formats,
                            allowed_models,
                            ip_rules,
                            rate_limit,
                            concurrent_limit,
                            force_capabilities,
                            feature_settings: feature_settings.clone(),
                            is_active: mode.preserves_active_state() && is_active,
                            expires_at_unix_secs,
                            auto_delete_on_expiry,
                            total_requests,
                            total_tokens,
                            total_cost_usd,
                        },
                    )
                    .await?;
                let Some(created) = created else {
                    return Ok(Err((
                        http::StatusCode::SERVICE_UNAVAILABLE,
                        json!({ "detail": "Admin system data unavailable" }),
                    )));
                };
                let created_api_key_id = created.api_key_id.clone();
                if let Some(journal) = mutation_journal.as_deref_mut() {
                    journal
                        .user_api_key_ids
                        .insert((user_id.clone(), created_api_key_id.clone()));
                }
                existing_api_keys_by_hash.insert(key_hash, created);
                if let Some(source_api_key_id) = source_api_key_id {
                    imported_api_key_id_map.insert(source_api_key_id, created_api_key_id);
                }
                stats.api_keys.created += 1;
            }
        }

        if !standalone_keys.is_empty() {
            let Some(standalone_owner_id) = standalone_owner_id else {
                stats.standalone_keys.skipped += standalone_keys.len() as u64;
                stats
                    .errors
                    .push("无法导入独立余额 Key: 当前管理员用户记录不存在".to_string());
                if !mode.is_rollback_checkpoint() {
                    if let Some(summary) = self
                        .import_admin_system_user_usage_aggregates(
                            root.get("usage_aggregates"),
                            &supplemental_user_usage_aggregates,
                            &imported_user_id_map,
                            &imported_api_key_id_map,
                            merge_mode,
                        )
                        .await?
                    {
                        stats.usage_aggregates = Some(summary);
                    }
                }
                return Ok(Ok(json!({
                    "message": "用户数据导入成功",
                    "stats": stats,
                })));
            };

            let existing_standalone_keys = self
                .list_auth_api_key_export_standalone_records()
                .await?
                .into_iter()
                .collect::<Vec<_>>();
            let mut existing_standalone_by_hash = BTreeMap::new();
            for record in existing_standalone_keys {
                let api_key_id = record.api_key_id.clone();
                existing_standalone_by_hash.insert(record.key_hash.clone(), record.clone());
                if mode.is_rollback_checkpoint() {
                    existing_standalone_by_hash
                        .entry(imported_api_key_tombstone(&api_key_id))
                        .or_insert(record);
                }
            }

            for (index, raw_key) in standalone_keys.iter().enumerate() {
                let key = match imported_object_field(raw_key, &format!("standalone_keys[{index}]"))
                {
                    Ok(value) => value,
                    Err(detail) => return Ok(Err(invalid_request(detail))),
                };
                let Some(key_material) = invalid_value!(self
                    .resolve_imported_system_user_api_key_material(
                        key,
                        users_export_version,
                        mode,
                    ))
                else {
                    stats.standalone_keys.skipped += 1;
                    stats
                        .errors
                        .push(format!("跳过无效独立余额 Key: standalone_keys[{index}]"));
                    continue;
                };
                let key_hash = key_material.key_hash;
                let key_plaintext = key_material.key_plaintext;
                let source_api_key_id =
                    invalid_value!(imported_optional_string(key.get("api_key_id")));
                let name = invalid_value!(imported_optional_string(key.get("name")));
                let allowed_providers = invalid_value!(normalize_imported_user_string_list(
                    key,
                    "allowed_providers"
                ));
                let allowed_api_formats = invalid_value!(normalize_imported_user_api_formats(
                    key,
                    "allowed_api_formats"
                ));
                let allowed_models =
                    invalid_value!(normalize_imported_user_string_list(key, "allowed_models"));
                let ip_rules = invalid_value!(normalize_imported_user_ip_rules(key));
                let rate_limit =
                    invalid_value!(imported_optional_i32(key.get("rate_limit"), "rate_limit"))
                        .unwrap_or(0);
                let concurrent_limit = invalid_value!(imported_optional_i32(
                    key.get("concurrent_limit"),
                    "concurrent_limit"
                ));
                if concurrent_limit.is_some_and(|value| value < 0) {
                    return Ok(Err(invalid_request("concurrent_limit 必须是非负整数")));
                }
                let force_capabilities = imported_optional_value(key.get("force_capabilities"));
                let is_active =
                    invalid_value!(imported_optional_bool(key.get("is_active"))).unwrap_or(false);
                let expires_at_unix_secs = invalid_value!(imported_rfc3339_to_unix_secs(
                    key.get("expires_at"),
                    "expires_at"
                ));
                let auto_delete_on_expiry =
                    invalid_value!(imported_optional_bool(key.get("auto_delete_on_expiry")))
                        .unwrap_or(false);
                let imported_total_requests = invalid_value!(imported_optional_u64(
                    key.get("total_requests"),
                    "total_requests"
                ));
                let total_requests = imported_total_requests.unwrap_or(0);
                let imported_total_tokens = invalid_value!(imported_optional_u64(
                    key.get("total_tokens"),
                    "total_tokens"
                ));
                let total_tokens = imported_total_tokens.unwrap_or(0);
                let imported_total_cost_usd = invalid_value!(imported_optional_f64(
                    key.get("total_cost_usd"),
                    "total_cost_usd"
                ));
                let total_cost_usd = imported_total_cost_usd.unwrap_or(0.0);
                let feature_settings = invalid_value!(imported_optional_json_object(
                    key.get("feature_settings"),
                    "feature_settings"
                )
                .and_then(normalize_admin_feature_settings));
                let wallet_payload = match key.get("wallet") {
                    Some(Value::Object(map)) => Some(map),
                    Some(Value::Null) | None => None,
                    Some(_) => return Ok(Err(invalid_request("wallet 必须是对象"))),
                };
                let unlimited =
                    invalid_value!(imported_optional_bool(key.get("unlimited"))).unwrap_or(false);
                let wallet_target = match wallet_payload {
                    Some(wallet) => Some(invalid_value!(normalize_imported_wallet_target(
                        Some(wallet),
                        unlimited,
                    ))),
                    None => None,
                };

                if let Some(existing_key) = existing_standalone_by_hash.get(&key_hash).cloned() {
                    match merge_mode {
                        AdminImportMergeMode::Skip => {
                            stats.standalone_keys.skipped += 1;
                        }
                        AdminImportMergeMode::Error => {
                            return Ok(Err(invalid_request("独立余额 Key 已存在")));
                        }
                        AdminImportMergeMode::Overwrite => {
                            let key_encrypted = invalid_value!(self
                                .seal_imported_auth_api_key_secret(
                                    key_plaintext.as_deref(),
                                    &existing_key.user_id,
                                    &existing_key.api_key_id,
                                    &key_hash,
                                    true,
                                ));
                            if let Some(journal) = mutation_journal.as_deref_mut() {
                                journal
                                    .existing_standalone_api_keys
                                    .entry(existing_key.api_key_id.clone())
                                    .or_insert_with(|| ExistingApiKeyMutation {
                                        before: existing_key.clone(),
                                        after: existing_key.clone(),
                                    });
                            }
                            let updated = self
                            .update_standalone_api_key_basic(
                                aether_data_runtime::repository::auth::UpdateStandaloneApiKeyBasicRecord {
                                    api_key_id: existing_key.api_key_id.clone(),
                                    key_encrypted: key_encrypted.clone(),
                                    key_encrypted_present: key_encrypted.is_some()
                                        || mode == SystemImportMode::RecoveryRollbackCheckpoint,
                                    name: name.clone(),
                                    name_present: name.is_some(),
                                    force_capabilities: None,
                                    rate_limit_present: true,
                                    rate_limit: Some(rate_limit),
                                    concurrent_limit_present: key.contains_key("concurrent_limit"),
                                    concurrent_limit,
                                    allowed_providers: Some(allowed_providers.clone()),
                                    allowed_api_formats: Some(allowed_api_formats.clone()),
                                    allowed_models: Some(allowed_models.clone()),
                                    ip_rules: imported_ip_rules_present(key)
                                        .then(|| ip_rules.clone()),
                                    expires_at_present: false,
                                    expires_at_unix_secs: None,
                                    auto_delete_on_expiry_present: false,
                                    auto_delete_on_expiry: false,
                                },
                            )
                            .await?;
                            if updated.is_none() {
                                return Ok(Err((
                                    http::StatusCode::SERVICE_UNAVAILABLE,
                                    json!({ "detail": "Admin system data unavailable" }),
                                )));
                            }
                            self.refresh_existing_api_key_mutation(
                                mutation_journal.as_deref_mut(),
                                None,
                                &existing_key.api_key_id,
                                true,
                            )
                            .await?;
                            let _ = require_persisted!(
                                self.set_standalone_api_key_active(
                                    &existing_key.api_key_id,
                                    mode.preserves_active_state() && is_active,
                                )
                                .await?
                            );
                            self.refresh_existing_api_key_mutation(
                                mutation_journal.as_deref_mut(),
                                None,
                                &existing_key.api_key_id,
                                true,
                            )
                            .await?;
                            if key.contains_key("feature_settings") {
                                let _ = require_persisted!(
                                    self.set_standalone_api_key_feature_settings(
                                        &existing_key.api_key_id,
                                        feature_settings.clone(),
                                    )
                                    .await?
                                );
                                self.refresh_existing_api_key_mutation(
                                    mutation_journal.as_deref_mut(),
                                    None,
                                    &existing_key.api_key_id,
                                    true,
                                )
                                .await?;
                            }
                            if imported_total_requests.is_some()
                                || imported_total_tokens.is_some()
                                || imported_total_cost_usd.is_some()
                            {
                                let updated_usage = self
                                    .set_api_key_usage_totals(
                                        &existing_key.api_key_id,
                                        imported_total_requests
                                            .unwrap_or(existing_key.total_requests),
                                        imported_total_tokens.unwrap_or(existing_key.total_tokens),
                                        imported_total_cost_usd
                                            .unwrap_or(existing_key.total_cost_usd),
                                    )
                                    .await?;
                                if updated_usage.is_none() {
                                    return Ok(Err((
                                        http::StatusCode::SERVICE_UNAVAILABLE,
                                        json!({ "detail": "Admin system data unavailable" }),
                                    )));
                                }
                                self.refresh_existing_api_key_mutation(
                                    mutation_journal.as_deref_mut(),
                                    None,
                                    &existing_key.api_key_id,
                                    true,
                                )
                                .await?;
                            }
                            if key.contains_key("expires_at")
                                || key.contains_key("auto_delete_on_expiry")
                                || key.contains_key("force_capabilities")
                            {
                                stats.errors.push(
                                    "现有独立余额 Key 仅覆盖基础字段；高级导入字段保持原值"
                                        .to_string(),
                                );
                            }
                            if let Some(wallet_target) = wallet_target.as_ref() {
                                self.sync_imported_api_key_wallet(
                                    &existing_key.api_key_id,
                                    wallet_target,
                                    key.get("name")
                                        .and_then(Value::as_str)
                                        .unwrap_or("独立余额 Key"),
                                    mutation_journal.as_deref_mut(),
                                )
                                .await?;
                            }
                            stats.standalone_keys.updated += 1;
                            if let Some(source_api_key_id) = source_api_key_id.clone() {
                                imported_api_key_id_map
                                    .insert(source_api_key_id, existing_key.api_key_id.clone());
                            }
                        }
                    }
                    continue;
                }

                let api_key_id = imported_api_key_id_for_mode(source_api_key_id.as_deref(), mode);
                let key_encrypted = invalid_value!(self.seal_imported_auth_api_key_secret(
                    key_plaintext.as_deref(),
                    &standalone_owner_id,
                    &api_key_id,
                    &key_hash,
                    true,
                ));
                let created = self
                    .create_standalone_api_key(
                        aether_data_runtime::repository::auth::CreateStandaloneApiKeyRecord {
                            user_id: standalone_owner_id.clone(),
                            api_key_id,
                            key_hash: key_hash.clone(),
                            key_encrypted,
                            name,
                            allowed_providers,
                            allowed_api_formats,
                            allowed_models,
                            ip_rules,
                            rate_limit: Some(rate_limit),
                            concurrent_limit,
                            force_capabilities,
                            is_active: mode.preserves_active_state() && is_active,
                            expires_at_unix_secs,
                            auto_delete_on_expiry,
                            total_requests,
                            total_tokens,
                            total_cost_usd,
                        },
                    )
                    .await?;
                let Some(created) = created else {
                    return Ok(Err((
                        http::StatusCode::SERVICE_UNAVAILABLE,
                        json!({ "detail": "Admin system data unavailable" }),
                    )));
                };
                let created_api_key_id = created.api_key_id.clone();
                if let Some(journal) = mutation_journal.as_deref_mut() {
                    journal
                        .standalone_api_key_ids
                        .insert(created_api_key_id.clone());
                }
                if key.contains_key("feature_settings") {
                    let _ = require_persisted!(
                        self.set_standalone_api_key_feature_settings(
                            &created.api_key_id,
                            feature_settings.clone(),
                        )
                        .await?
                    );
                }
                if let Some(wallet_target) = wallet_target.as_ref() {
                    self.sync_imported_api_key_wallet(
                        &created.api_key_id,
                        wallet_target,
                        created.name.as_deref().unwrap_or("独立余额 Key"),
                        mutation_journal.as_deref_mut(),
                    )
                    .await?;
                }
                existing_standalone_by_hash.insert(key_hash, created);
                if let Some(source_api_key_id) = source_api_key_id {
                    imported_api_key_id_map.insert(source_api_key_id, created_api_key_id);
                }
                stats.standalone_keys.created += 1;
            }
        }

        if !mode.is_rollback_checkpoint() {
            if let Some(summary) = self
                .import_admin_system_user_usage_aggregates(
                    root.get("usage_aggregates"),
                    &supplemental_user_usage_aggregates,
                    &imported_user_id_map,
                    &imported_api_key_id_map,
                    merge_mode,
                )
                .await?
            {
                stats.usage_aggregates = Some(summary);
            }
        }

        Ok(Ok(json!({
            "message": "用户数据导入成功",
            "stats": stats,
        })))
    }

    fn seal_imported_auth_api_key_secret(
        &self,
        plaintext: Option<&str>,
        user_id: &str,
        api_key_id: &str,
        key_hash: &str,
        is_standalone: bool,
    ) -> Result<Option<String>, String> {
        plaintext
            .map(|plaintext| {
                seal_auth_api_key_secret(
                    self.app(),
                    user_id,
                    api_key_id,
                    key_hash,
                    is_standalone,
                    plaintext,
                )
                .map_err(|_| "gateway 无法为目的 API Key 记录加密恢复凭据".to_string())
            })
            .transpose()
    }
}
