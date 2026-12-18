//! Simulate user, group and key merges and check usage aggregate conflicts.
use super::super::AdminAppState;
use super::usage::{
    build_imported_usage_aggregate_snapshot, build_imported_user_usage_total_aggregates,
    validate_imported_usage_aggregate_dimensions, validate_imported_usage_aggregate_storage,
};
use super::user_fields::{
    build_imported_user_group_record, imported_api_key_tombstone,
    imported_existing_user_is_protected, imported_object_field, imported_optional_bool,
    imported_optional_f64, imported_optional_i32, imported_optional_json_object,
    imported_optional_string, imported_optional_u64, imported_rfc3339_to_unix_secs,
    imported_user_list_policy_mode, imported_user_rate_limit_policy_mode,
    insert_imported_id_mapping, normalize_imported_system_user_role,
    normalize_imported_user_api_formats, normalize_imported_user_ip_rules,
    normalize_imported_user_string_list, resolve_imported_password_hash,
    resolve_imported_user_group_ids, validate_imported_system_users_export_version_for_mode,
    validate_imported_u64_storage, validate_rollback_user_source_id,
};
use super::wallet::normalize_imported_wallet_target;
use super::{invalid_request, SystemImportMode};
use crate::api::handlers::admin::users::normalize_admin_feature_settings;
use crate::GatewayError;
use aether_admin::system::AdminImportMergeMode;
use aether_data_runtime::repository::system::{
    AdminSystemUsageAggregateImportMode, AdminSystemUsageAggregateSnapshot,
};
use axum::http;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
struct SimulatedImportedUser {
    id: String,
    email: Option<String>,
    username: String,
    role: String,
    existed_before_import: bool,
}

#[derive(Debug, Clone)]
struct SimulatedImportedApiKey {
    owner_id: String,
    is_standalone: bool,
    target_id: String,
    existed_before_import: bool,
}

fn replace_simulated_imported_user(
    users_by_id: &mut BTreeMap<String, SimulatedImportedUser>,
    email_owners: &mut BTreeMap<String, String>,
    username_owners: &mut BTreeMap<String, String>,
    released_emails: &mut BTreeSet<String>,
    released_usernames: &mut BTreeSet<String>,
    user: SimulatedImportedUser,
) {
    if let Some(previous) = users_by_id.remove(&user.id) {
        if previous.email != user.email {
            if previous
                .email
                .as_ref()
                .is_some_and(|email| email_owners.get(email) == Some(&previous.id))
            {
                let previous_email = previous.email.as_deref().unwrap();
                email_owners.remove(previous_email);
                released_emails.insert(previous_email.to_string());
            }
        }
        if previous.username != user.username
            && username_owners.get(&previous.username) == Some(&previous.id)
        {
            username_owners.remove(&previous.username);
            released_usernames.insert(previous.username);
        }
    }
    if let Some(email) = user.email.as_ref() {
        released_emails.remove(email);
        email_owners.insert(email.clone(), user.id.clone());
    }
    released_usernames.remove(&user.username);
    username_owners.insert(user.username.clone(), user.id.clone());
    users_by_id.insert(user.id.clone(), user);
}

fn simulated_imported_user_id_by_identifier(
    email_owners: &BTreeMap<String, String>,
    username_owners: &BTreeMap<String, String>,
    identifier: &str,
) -> Option<String> {
    email_owners
        .get(identifier)
        .or_else(|| username_owners.get(identifier))
        .cloned()
}

fn simulated_imported_user_from_auth_record(
    user: &aether_data_runtime::repository::users::StoredUserAuthRecord,
) -> SimulatedImportedUser {
    SimulatedImportedUser {
        id: user.id.clone(),
        email: user.email.clone(),
        username: user.username.clone(),
        role: user.role.clone(),
        existed_before_import: true,
    }
}

impl<'a> AdminAppState<'a> {
    pub(super) async fn prevalidate_admin_system_users_import(
        &self,
        request_body: &[u8],
        operator_id: Option<&str>,
        mode: SystemImportMode,
    ) -> Result<Result<(), (http::StatusCode, Value)>, GatewayError> {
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
                )))
            }
        };
        let users_export_version = invalid!(
            validate_imported_system_users_export_version_for_mode(root.get("version"), mode)
        );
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
        // Aggregate rollback restores identity/configuration only. Runtime usage rows are left
        // untouched so a request that completes concurrently cannot be overwritten by the
        // checkpoint. Skip both parsing and conflict validation in this mode; the rollback body
        // also strips these fields before it reaches the regular importer.
        let usage_aggregate_snapshot = if mode.is_rollback_checkpoint() {
            AdminSystemUsageAggregateSnapshot::default()
        } else {
            let supplemental = invalid!(build_imported_user_usage_total_aggregates(
                users,
                root.get("exported_at")
            ));
            let snapshot = invalid!(build_imported_usage_aggregate_snapshot(
                root.get("usage_aggregates"),
                &supplemental,
            ));
            invalid!(validate_imported_usage_aggregate_storage(&snapshot));
            snapshot
        };

        let default_group_id = self.effective_default_user_group_id().await?;
        let mut groups_by_name = self
            .list_user_groups()
            .await?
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
            let group = invalid!(imported_object_field(
                raw_group,
                &format!("user_groups[{index}]"),
            ));
            let (export_id, normalized_name, record) = invalid!(build_imported_user_group_record(
                group,
                &format!("user_groups[{index}]")
            ));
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
                continue;
            }
            let existing_by_id = mode
                .is_rollback_checkpoint()
                .then(|| {
                    export_id.as_deref().and_then(|export_id| {
                        groups_by_name.values().find(|group| group.id == export_id)
                    })
                })
                .flatten();
            if mode.is_rollback_checkpoint() && export_id.is_some() && existing_by_id.is_none() {
                return Ok(Err(invalid_request(format!(
                    "回滚检查点用户组 '{}' 不存在；拒绝按名称匹配",
                    export_id.as_deref().unwrap_or_default()
                ))));
            }
            if let Some(existing) = existing_by_id.or_else(|| groups_by_name.get(&normalized_name))
            {
                if merge_mode == AdminImportMergeMode::Error {
                    return Ok(Err(invalid_request(format!(
                        "用户组 '{}' 已存在",
                        existing.name
                    ))));
                }
                if let Some(export_id) = export_id {
                    imported_group_id_map.insert(export_id, existing.id.clone());
                }
                imported_group_name_map.insert(normalized_name, existing.id.clone());
            } else {
                let synthetic_id = format!("prevalidated-group-{index}");
                let stored = aether_data_runtime::repository::users::StoredUserGroup::new(
                    synthetic_id.clone(),
                    record.name.clone(),
                    normalized_name.clone(),
                    record.description.clone(),
                    record.priority,
                    record.allowed_providers.clone().map(Value::from),
                    record.allowed_providers_mode.clone(),
                    record.allowed_api_formats.clone().map(Value::from),
                    record.allowed_api_formats_mode.clone(),
                    record.allowed_models.clone().map(Value::from),
                    record.allowed_models_mode.clone(),
                    record.rate_limit,
                    record.rate_limit_mode.clone(),
                    None,
                    None,
                )
                .map_err(|err| GatewayError::Internal(err.to_string()))?;
                if let Some(export_id) = export_id {
                    imported_group_id_map.insert(export_id, synthetic_id.clone());
                }
                imported_group_name_map.insert(normalized_name.clone(), synthetic_id);
                groups_by_name.insert(normalized_name, stored);
            }
        }

        let standalone_owner_id = match operator_id {
            Some(candidate) => match self.find_user_auth_by_id(candidate).await? {
                Some(user) if crate::identity::roles::is_full_admin_role(&user.role) => {
                    Some(user.id)
                }
                _ => None,
            },
            None => None,
        };
        let mut simulated_users_by_id = BTreeMap::<String, SimulatedImportedUser>::new();
        let mut simulated_email_owners = BTreeMap::<String, String>::new();
        let mut simulated_username_owners = BTreeMap::<String, String>::new();
        let mut released_emails = BTreeSet::<String>::new();
        let mut released_usernames = BTreeSet::<String>::new();
        let mut api_keys_by_hash = BTreeMap::<String, SimulatedImportedApiKey>::new();
        let mut imported_api_key_hashes = BTreeSet::<String>::new();
        let mut imported_user_id_map = BTreeMap::<String, String>::new();
        let mut imported_api_key_id_map = BTreeMap::<String, String>::new();
        for user in self.list_export_users().await? {
            replace_simulated_imported_user(
                &mut simulated_users_by_id,
                &mut simulated_email_owners,
                &mut simulated_username_owners,
                &mut released_emails,
                &mut released_usernames,
                SimulatedImportedUser {
                    id: user.id,
                    email: user.email,
                    username: user.username,
                    role: user.role,
                    existed_before_import: true,
                },
            );
        }
        #[cfg(test)]
        if let Some(store) = self.app().auth_user_store.as_ref() {
            for user in store.lock().expect("auth user store should lock").values() {
                replace_simulated_imported_user(
                    &mut simulated_users_by_id,
                    &mut simulated_email_owners,
                    &mut simulated_username_owners,
                    &mut released_emails,
                    &mut released_usernames,
                    simulated_imported_user_from_auth_record(user),
                );
            }
        }
        for record in self.list_auth_api_key_export_standalone_records().await? {
            let simulated = SimulatedImportedApiKey {
                owner_id: record.user_id,
                is_standalone: true,
                target_id: record.api_key_id.clone(),
                existed_before_import: true,
            };
            api_keys_by_hash.insert(record.key_hash, simulated.clone());
            if mode.is_rollback_checkpoint() {
                api_keys_by_hash
                    .entry(imported_api_key_tombstone(&record.api_key_id))
                    .or_insert(simulated);
            }
        }
        let now_unix_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|duration| duration.as_secs())
            .unwrap_or(0);

        for (index, raw_user) in users.iter().enumerate() {
            let user = invalid!(imported_object_field(raw_user, &format!("users[{index}]")));
            let source_user_id = invalid!(imported_optional_string(user.get("id")));
            invalid!(validate_rollback_user_source_id(
                mode,
                source_user_id.as_deref(),
            ));
            let Some(role) = invalid!(normalize_imported_system_user_role(user.get("role"), mode))
            else {
                invalid!(imported_optional_string(user.get("email")));
                invalid!(imported_optional_string(user.get("username")));
                continue;
            };
            let email = invalid!(imported_optional_string(user.get("email")))
                .map(|value| value.to_ascii_lowercase());
            let username = invalid!(imported_optional_string(user.get("username")))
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
            invalid!(imported_optional_bool(user.get("email_verified")));
            invalid!(resolve_imported_password_hash(
                user,
                users_export_version,
                mode,
            ));
            let allowed_providers = invalid!(normalize_imported_user_string_list(
                user,
                "allowed_providers"
            ));
            let allowed_api_formats = invalid!(normalize_imported_user_api_formats(
                user,
                "allowed_api_formats"
            ));
            let allowed_models =
                invalid!(normalize_imported_user_string_list(user, "allowed_models"));
            let rate_limit = invalid!(imported_optional_i32(user.get("rate_limit"), "rate_limit"));
            invalid!(imported_user_list_policy_mode(
                user,
                "allowed_providers_mode",
                "allowed_providers",
                &allowed_providers,
            ));
            invalid!(imported_user_list_policy_mode(
                user,
                "allowed_api_formats_mode",
                "allowed_api_formats",
                &allowed_api_formats,
            ));
            invalid!(imported_user_list_policy_mode(
                user,
                "allowed_models_mode",
                "allowed_models",
                &allowed_models,
            ));
            invalid!(imported_user_rate_limit_policy_mode(
                user,
                "rate_limit_mode",
                "rate_limit",
                rate_limit,
            ));
            let group_ids = invalid!(resolve_imported_user_group_ids(
                user,
                &imported_group_id_map,
                &imported_group_name_map,
                &groups_by_name,
            ));
            if user.contains_key("group_ids") || user.contains_key("group_names") {
                let group_ids = self.include_default_user_group_ids(&group_ids).await?;
                let known_group_ids = groups_by_name
                    .values()
                    .map(|group| group.id.as_str())
                    .collect::<BTreeSet<_>>();
                if group_ids
                    .iter()
                    .any(|group_id| !known_group_ids.contains(group_id.as_str()))
                {
                    return Ok(Err(invalid_request(format!(
                        "用户 '{}' 的用户组不存在",
                        email.clone().unwrap_or(username.clone())
                    ))));
                }
            }
            invalid!(imported_optional_bool(user.get("is_active")));
            invalid!(imported_optional_json_object(
                user.get("model_capability_settings"),
                "model_capability_settings",
            ));
            invalid!(imported_optional_json_object(
                user.get("feature_settings"),
                "feature_settings",
            )
            .and_then(normalize_admin_feature_settings));
            let wallet = match user.get("wallet") {
                Some(Value::Object(map)) => Some(map),
                Some(Value::Null) | None => None,
                Some(_) => return Ok(Err(invalid_request("wallet 必须是对象"))),
            };
            if let Some(wallet) = wallet {
                invalid!(normalize_imported_wallet_target(Some(wallet), false));
            }

            // Rollback checkpoints originate from this deployment and carry stable user IDs.
            // Never fall back to mutable email/username fields: if the checkpoint ID disappeared
            // concurrently, guessing could overwrite an unrelated user.
            let existing_user = if mode.is_rollback_checkpoint() {
                let mut existing = source_user_id
                    .as_deref()
                    .and_then(|user_id| simulated_users_by_id.get(user_id).cloned());
                if existing.is_none() {
                    if let Some(source_user_id) = source_user_id.as_deref() {
                        if let Some(record) = self.find_user_auth_by_id(source_user_id).await? {
                            let simulated = simulated_imported_user_from_auth_record(&record);
                            replace_simulated_imported_user(
                                &mut simulated_users_by_id,
                                &mut simulated_email_owners,
                                &mut simulated_username_owners,
                                &mut released_emails,
                                &mut released_usernames,
                                simulated.clone(),
                            );
                            existing = Some(simulated);
                        }
                    }
                }
                if existing.is_none() {
                    let source_user_id = source_user_id.as_deref().unwrap_or_default();
                    return Ok(Err(invalid_request(format!(
                        "回滚检查点用户 '{source_user_id}' 不存在；拒绝按 email/username 匹配"
                    ))));
                }
                existing
            } else {
                let mut existing_user = None;
                if let Some(email) = email.as_deref() {
                    if let Some(user_id) = simulated_imported_user_id_by_identifier(
                        &simulated_email_owners,
                        &simulated_username_owners,
                        email,
                    ) {
                        existing_user = simulated_users_by_id.get(&user_id).cloned();
                    } else if !released_emails.contains(email)
                        && !released_usernames.contains(email)
                    {
                        if let Some(record) = self.find_user_auth_by_identifier(email).await? {
                            let simulated = simulated_imported_user_from_auth_record(&record);
                            replace_simulated_imported_user(
                                &mut simulated_users_by_id,
                                &mut simulated_email_owners,
                                &mut simulated_username_owners,
                                &mut released_emails,
                                &mut released_usernames,
                                simulated.clone(),
                            );
                            existing_user = Some(simulated);
                        }
                    }
                }
                if existing_user.is_none() {
                    if let Some(user_id) = simulated_imported_user_id_by_identifier(
                        &simulated_email_owners,
                        &simulated_username_owners,
                        &username,
                    ) {
                        existing_user = simulated_users_by_id.get(&user_id).cloned();
                    } else if !released_emails.contains(&username)
                        && !released_usernames.contains(&username)
                    {
                        if let Some(record) = self.find_user_auth_by_identifier(&username).await? {
                            let simulated = simulated_imported_user_from_auth_record(&record);
                            replace_simulated_imported_user(
                                &mut simulated_users_by_id,
                                &mut simulated_email_owners,
                                &mut simulated_username_owners,
                                &mut released_emails,
                                &mut released_usernames,
                                simulated.clone(),
                            );
                            existing_user = Some(simulated);
                        }
                    }
                }
                existing_user
            };

            let label = email.clone().unwrap_or(username.clone());
            let simulated_user = if let Some(existing) = existing_user {
                if imported_existing_user_is_protected(&existing.role, mode) {
                    continue;
                }
                match merge_mode {
                    AdminImportMergeMode::Skip => continue,
                    AdminImportMergeMode::Error => {
                        return Ok(Err(invalid_request(format!("用户 '{label}' 已存在"))));
                    }
                    AdminImportMergeMode::Overwrite => {}
                }
                if let Some(email) = email.as_deref() {
                    let taken_in_simulation = simulated_email_owners
                        .get(email)
                        .is_some_and(|owner_id| owner_id != &existing.id);
                    let taken_in_database = !released_emails.contains(email)
                        && self
                            .is_other_user_auth_email_taken(email, &existing.id)
                            .await?;
                    if taken_in_simulation || taken_in_database {
                        return Ok(Err(invalid_request(format!("邮箱已存在: {email}"))));
                    }
                }
                let username_taken_in_simulation = simulated_username_owners
                    .get(&username)
                    .is_some_and(|owner_id| owner_id != &existing.id);
                let username_taken_in_database = !released_usernames.contains(&username)
                    && self
                        .is_other_user_auth_username_taken(&username, &existing.id)
                        .await?;
                if username_taken_in_simulation || username_taken_in_database {
                    return Ok(Err(invalid_request(format!("用户名已存在: {username}"))));
                }
                SimulatedImportedUser {
                    id: existing.id,
                    email: email.clone().or(existing.email),
                    username,
                    role,
                    existed_before_import: existing.existed_before_import,
                }
            } else {
                if email.as_ref().is_some_and(|email| {
                    simulated_email_owners.contains_key(email)
                        || (!released_emails.contains(email)
                            && simulated_username_owners.contains_key(email))
                }) || simulated_username_owners.contains_key(&username)
                {
                    return Ok(Err(invalid_request(format!("用户 '{label}' 已存在"))));
                }
                SimulatedImportedUser {
                    id: format!("prevalidated-user-{index}"),
                    email,
                    username,
                    role,
                    existed_before_import: false,
                }
            };
            let user_id = simulated_user.id.clone();
            let existed_before_import = simulated_user.existed_before_import;
            replace_simulated_imported_user(
                &mut simulated_users_by_id,
                &mut simulated_email_owners,
                &mut simulated_username_owners,
                &mut released_emails,
                &mut released_usernames,
                simulated_user,
            );
            if let Some(source_user_id) = source_user_id {
                invalid!(insert_imported_id_mapping(
                    &mut imported_user_id_map,
                    source_user_id,
                    user_id.clone(),
                    "users[].id",
                ));
            }

            if existed_before_import {
                for record in self
                    .list_auth_api_key_export_records_by_user_ids(std::slice::from_ref(&user_id))
                    .await?
                    .into_iter()
                    .filter(|record| !record.is_standalone)
                {
                    let simulated = SimulatedImportedApiKey {
                        owner_id: user_id.clone(),
                        is_standalone: false,
                        target_id: record.api_key_id.clone(),
                        existed_before_import: true,
                    };
                    api_keys_by_hash
                        .entry(record.key_hash)
                        .or_insert_with(|| simulated.clone());
                    if mode.is_rollback_checkpoint() {
                        api_keys_by_hash
                            .entry(imported_api_key_tombstone(&record.api_key_id))
                            .or_insert(simulated);
                    }
                }
            }

            let imported_api_keys = match user.get("api_keys") {
                Some(Value::Array(items)) => items,
                Some(_) => return Ok(Err(invalid_request("api_keys 必须是数组"))),
                None => &empty,
            };
            for (key_index, raw_key) in imported_api_keys.iter().enumerate() {
                let key = invalid!(imported_object_field(
                    raw_key,
                    &format!("users[{index}].api_keys[{key_index}]"),
                ));
                invalid!(self.prevalidate_imported_auth_api_key(key, users_export_version, mode,));
                let source_api_key_id = invalid!(imported_optional_string(key.get("api_key_id")));
                let Some(key_material) = invalid!(self
                    .resolve_imported_system_user_api_key_material(
                        key,
                        users_export_version,
                        mode,
                    ))
                else {
                    continue;
                };
                let key_hash = key_material.key_hash;
                if !imported_api_key_hashes.insert(key_hash.clone()) {
                    return Ok(Err(invalid_request("API Key 在导入文档中重复")));
                }
                if !api_keys_by_hash.contains_key(&key_hash) {
                    if let Some(snapshot) = self
                        .app()
                        .data
                        .read_auth_api_key_snapshot_by_key_hash_strong(&key_hash, now_unix_secs)
                        .await
                        .map_err(|err| GatewayError::Internal(err.to_string()))?
                    {
                        api_keys_by_hash.insert(
                            key_hash.clone(),
                            SimulatedImportedApiKey {
                                owner_id: snapshot.user_id,
                                is_standalone: snapshot.api_key_is_standalone,
                                target_id: snapshot.api_key_id,
                                existed_before_import: true,
                            },
                        );
                    }
                }
                if let Some(existing_key) = api_keys_by_hash.get(&key_hash) {
                    if existing_key.owner_id != user_id || existing_key.is_standalone {
                        return Ok(Err(invalid_request(
                            "API Key 已存在且属于其他用户或独立余额 Key",
                        )));
                    }
                    if merge_mode == AdminImportMergeMode::Error {
                        return Ok(Err(invalid_request(format!(
                            "用户 '{label}' 的 API Key 已存在"
                        ))));
                    }
                    if merge_mode == AdminImportMergeMode::Overwrite {
                        if let Some(source_api_key_id) = source_api_key_id {
                            invalid!(insert_imported_id_mapping(
                                &mut imported_api_key_id_map,
                                source_api_key_id,
                                existing_key.target_id.clone(),
                                "api_key_id",
                            ));
                        }
                    }
                } else {
                    let target_id = format!("prevalidated-api-key-{index}-{key_index}");
                    if let Some(source_api_key_id) = source_api_key_id {
                        invalid!(insert_imported_id_mapping(
                            &mut imported_api_key_id_map,
                            source_api_key_id,
                            target_id.clone(),
                            "api_key_id",
                        ));
                    }
                    api_keys_by_hash.insert(
                        key_hash,
                        SimulatedImportedApiKey {
                            owner_id: user_id.clone(),
                            is_standalone: false,
                            target_id,
                            existed_before_import: false,
                        },
                    );
                }
            }
        }

        if let Some(standalone_owner_id) = standalone_owner_id {
            for (index, raw_key) in standalone_keys.iter().enumerate() {
                let key = invalid!(imported_object_field(
                    raw_key,
                    &format!("standalone_keys[{index}]"),
                ));
                invalid!(self.prevalidate_imported_auth_api_key(key, users_export_version, mode,));
                let source_api_key_id = invalid!(imported_optional_string(key.get("api_key_id")));
                let Some(key_material) = invalid!(self
                    .resolve_imported_system_user_api_key_material(
                        key,
                        users_export_version,
                        mode,
                    ))
                else {
                    continue;
                };
                let key_hash = key_material.key_hash;
                if !imported_api_key_hashes.insert(key_hash.clone()) {
                    return Ok(Err(invalid_request("API Key 在导入文档中重复")));
                }
                let wallet = match key.get("wallet") {
                    Some(Value::Object(map)) => Some(map),
                    Some(Value::Null) | None => None,
                    Some(_) => return Ok(Err(invalid_request("wallet 必须是对象"))),
                };
                let unlimited =
                    invalid!(imported_optional_bool(key.get("unlimited"))).unwrap_or(false);
                if let Some(wallet) = wallet {
                    invalid!(normalize_imported_wallet_target(Some(wallet), unlimited));
                }
                if !api_keys_by_hash.contains_key(&key_hash) {
                    if let Some(snapshot) = self
                        .app()
                        .data
                        .read_auth_api_key_snapshot_by_key_hash_strong(&key_hash, now_unix_secs)
                        .await
                        .map_err(|err| GatewayError::Internal(err.to_string()))?
                    {
                        api_keys_by_hash.insert(
                            key_hash.clone(),
                            SimulatedImportedApiKey {
                                owner_id: snapshot.user_id,
                                is_standalone: snapshot.api_key_is_standalone,
                                target_id: snapshot.api_key_id,
                                existed_before_import: true,
                            },
                        );
                    }
                }
                if let Some(existing_key) = api_keys_by_hash.get(&key_hash) {
                    if !existing_key.is_standalone {
                        return Ok(Err(invalid_request("独立余额 Key 已存在且属于普通用户")));
                    }
                    if merge_mode == AdminImportMergeMode::Error {
                        return Ok(Err(invalid_request("独立余额 Key 已存在")));
                    }
                    if merge_mode == AdminImportMergeMode::Overwrite {
                        if let Some(source_api_key_id) = source_api_key_id {
                            invalid!(insert_imported_id_mapping(
                                &mut imported_api_key_id_map,
                                source_api_key_id,
                                existing_key.target_id.clone(),
                                "api_key_id",
                            ));
                        }
                    }
                } else {
                    let target_id = format!("prevalidated-standalone-key-{index}");
                    if let Some(source_api_key_id) = source_api_key_id {
                        invalid!(insert_imported_id_mapping(
                            &mut imported_api_key_id_map,
                            source_api_key_id,
                            target_id.clone(),
                            "api_key_id",
                        ));
                    }
                    api_keys_by_hash.insert(
                        key_hash,
                        SimulatedImportedApiKey {
                            owner_id: standalone_owner_id.clone(),
                            is_standalone: true,
                            target_id,
                            existed_before_import: false,
                        },
                    );
                }
            }
        }

        invalid!(validate_imported_usage_aggregate_dimensions(
            &usage_aggregate_snapshot,
            &imported_user_id_map,
            &imported_api_key_id_map,
        ));

        if merge_mode == AdminImportMergeMode::Error {
            let persisted_user_target_ids = simulated_users_by_id
                .values()
                .filter(|user| user.existed_before_import)
                .map(|user| user.id.clone())
                .collect::<BTreeSet<_>>();
            let persisted_api_key_target_ids = api_keys_by_hash
                .values()
                .filter(|key| key.existed_before_import)
                .map(|key| key.target_id.clone())
                .collect::<BTreeSet<_>>();
            invalid!(
                self.prevalidate_imported_usage_aggregate_conflicts(
                    &usage_aggregate_snapshot,
                    &imported_user_id_map,
                    &imported_api_key_id_map,
                    &persisted_user_target_ids,
                    &persisted_api_key_target_ids,
                )
                .await
            );
        }

        Ok(Ok(()))
    }

    fn prevalidate_imported_auth_api_key(
        &self,
        key: &Map<String, Value>,
        users_export_version: (u32, u32),
        mode: SystemImportMode,
    ) -> Result<(), String> {
        if self
            .resolve_imported_system_user_api_key_material(key, users_export_version, mode)?
            .is_none()
        {
            return Ok(());
        }
        imported_optional_string(key.get("api_key_id"))?;
        imported_optional_string(key.get("name"))?;
        normalize_imported_user_string_list(key, "allowed_providers")?;
        normalize_imported_user_api_formats(key, "allowed_api_formats")?;
        normalize_imported_user_string_list(key, "allowed_models")?;
        normalize_imported_user_ip_rules(key)?;
        imported_optional_i32(key.get("rate_limit"), "rate_limit")?;
        let concurrent_limit =
            imported_optional_i32(key.get("concurrent_limit"), "concurrent_limit")?;
        if concurrent_limit.is_some_and(|value| value < 0) {
            return Err("concurrent_limit 必须是非负整数".to_string());
        }
        imported_optional_bool(key.get("is_active"))?;
        imported_rfc3339_to_unix_secs(key.get("expires_at"), "expires_at")?;
        imported_optional_bool(key.get("auto_delete_on_expiry"))?;
        if let Some(value) = imported_optional_u64(key.get("total_requests"), "total_requests")? {
            validate_imported_u64_storage(value, "total_requests")?;
        }
        if let Some(value) = imported_optional_u64(key.get("total_tokens"), "total_tokens")? {
            validate_imported_u64_storage(value, "total_tokens")?;
        }
        imported_optional_f64(key.get("total_cost_usd"), "total_cost_usd")?;
        imported_optional_json_object(key.get("feature_settings"), "feature_settings")
            .and_then(normalize_admin_feature_settings)?;
        Ok(())
    }

    async fn prevalidate_imported_usage_aggregate_conflicts(
        &self,
        snapshot: &AdminSystemUsageAggregateSnapshot,
        user_id_map: &BTreeMap<String, String>,
        api_key_id_map: &BTreeMap<String, String>,
        persisted_user_target_ids: &BTreeSet<String>,
        persisted_api_key_target_ids: &BTreeSet<String>,
    ) -> Result<(), String> {
        if snapshot.stats_daily.is_empty()
            && snapshot.stats_user_daily.is_empty()
            && snapshot.stats_daily_api_key.is_empty()
        {
            return Ok(());
        }

        if !self.app().data.has_backends() {
            return Ok(());
        }

        let persisted_user_ids = user_id_map
            .iter()
            .filter(|(_, target_id)| persisted_user_target_ids.contains(*target_id))
            .map(|(source_id, target_id)| (source_id.clone(), target_id.clone()))
            .collect::<BTreeMap<_, _>>();
        let persisted_api_key_ids = api_key_id_map
            .iter()
            .filter(|(_, target_id)| persisted_api_key_target_ids.contains(*target_id))
            .map(|(source_id, target_id)| (source_id.clone(), target_id.clone()))
            .collect::<BTreeMap<_, _>>();

        match self
            .import_admin_system_usage_aggregates(
                snapshot,
                &persisted_user_ids,
                &persisted_api_key_ids,
                AdminSystemUsageAggregateImportMode::ValidateError,
            )
            .await
        {
            Err(GatewayError::Client { message, .. }) => Err(message),
            Err(_) => {
                tracing::error!(
                    event_name = "admin_system_import_usage_prevalidation_error",
                    operation = "prevalidate_usage_aggregate_conflicts",
                    error_category = "repository_unavailable",
                    "admin system import usage prevalidation failed"
                );
                Err("Usage aggregate data temporarily unavailable".to_string())
            }
            Ok(_) => Ok(()),
        }
    }
}
