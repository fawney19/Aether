//! User document versions, scalar conversion, list policies and group mapping.
use super::super::AdminAppState;
use super::{ImportedApiKeyMaterial, SystemImportMode, ADMIN_SYSTEM_USERS_RECOVERY_IMPORT_VERSION};
use crate::api::handlers::admin::users::{
    hash_admin_user_api_key, normalize_admin_list_policy_mode,
    normalize_admin_rate_limit_policy_mode, normalize_admin_user_api_formats,
    normalize_admin_user_ip_rules, normalize_admin_user_string_list,
};
use aether_admin::system::{AdminImportMergeMode, ADMIN_SYSTEM_USERS_SUPPORTED_VERSIONS};
use aether_data_runtime::repository::system::AdminSystemUsageAggregateImportMode;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

fn imported_system_export_version(version: Option<&Value>) -> Result<(u32, u32), String> {
    let Some(Value::String(version)) = version else {
        return Err("version 必须是 x.y 字符串".to_string());
    };
    let version = version.trim();
    if version.is_empty() {
        return Err("version 必须是 x.y 字符串".to_string());
    }
    let mut parts = version.split('.');
    let Some(major) = parts.next().and_then(|value| value.parse::<u32>().ok()) else {
        return Err("version 必须是 x.y 字符串".to_string());
    };
    let Some(minor) = parts.next().and_then(|value| value.parse::<u32>().ok()) else {
        return Err("version 必须是 x.y 字符串".to_string());
    };
    Ok((major, minor))
}

pub(super) fn validate_imported_system_users_export_version(
    version: Option<&Value>,
) -> Result<(u32, u32), String> {
    let Some(Value::String(raw_version)) = version else {
        return Err("version 必须是 x.y 字符串".to_string());
    };
    let normalized = raw_version.trim();
    if normalized.is_empty() {
        return Err("version 必须是 x.y 字符串".to_string());
    }
    let parsed = imported_system_export_version(version)?;
    if !ADMIN_SYSTEM_USERS_SUPPORTED_VERSIONS.contains(&normalized) {
        return Err(format!(
            "不支持的用户数据版本: {normalized}，支持的版本: {}",
            ADMIN_SYSTEM_USERS_SUPPORTED_VERSIONS.join(", ")
        ));
    }
    Ok(parsed)
}

pub(super) fn validate_imported_system_users_export_version_for_mode(
    version: Option<&Value>,
    mode: SystemImportMode,
) -> Result<(u32, u32), String> {
    let parsed = validate_imported_system_users_export_version(version)?;
    if mode.restores_credentials() && parsed != ADMIN_SYSTEM_USERS_RECOVERY_IMPORT_VERSION {
        return Err(format!(
            "恢复备份仅支持用户数据版本 {}.{}",
            ADMIN_SYSTEM_USERS_RECOVERY_IMPORT_VERSION.0,
            ADMIN_SYSTEM_USERS_RECOVERY_IMPORT_VERSION.1,
        ));
    }
    Ok(parsed)
}

pub(super) fn usage_aggregate_import_mode(
    merge_mode: AdminImportMergeMode,
) -> AdminSystemUsageAggregateImportMode {
    match merge_mode {
        AdminImportMergeMode::Skip => AdminSystemUsageAggregateImportMode::Skip,
        AdminImportMergeMode::Overwrite => AdminSystemUsageAggregateImportMode::Overwrite,
        AdminImportMergeMode::Error => AdminSystemUsageAggregateImportMode::Error,
    }
}

pub(super) fn imported_object_field<'a>(
    value: &'a Value,
    field_name: &str,
) -> Result<&'a Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{field_name} 必须是对象"))
}

pub(super) fn imported_optional_string(value: Option<&Value>) -> Result<Option<String>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        _ => Err("字段必须是字符串".to_string()),
    }
}

pub(super) fn normalize_imported_system_user_role(
    value: Option<&Value>,
    mode: SystemImportMode,
) -> Result<Option<String>, String> {
    let raw_role = imported_optional_string(value)?.unwrap_or_else(|| "user".to_string());
    let role = crate::identity::roles::normalize_assignable_user_role(&raw_role)
        .ok_or_else(|| format!("不支持的用户角色: {raw_role}"))?;

    if crate::identity::roles::is_full_admin_role(role)
        || (crate::identity::roles::is_audit_admin_role(role) && !mode.allows_audit_admin_restore())
    {
        return Ok(None);
    }

    Ok(Some(role.to_string()))
}

pub(super) fn imported_existing_user_is_protected(role: &str, mode: SystemImportMode) -> bool {
    crate::identity::roles::is_full_admin_role(role)
        || (crate::identity::roles::is_audit_admin_role(role) && !mode.allows_audit_admin_restore())
}

pub(super) fn validate_rollback_user_source_id(
    mode: SystemImportMode,
    source_user_id: Option<&str>,
) -> Result<(), String> {
    if mode.is_rollback_checkpoint() && source_user_id.is_none() {
        return Err(
            "回滚检查点中的用户必须包含稳定的 users[].id；拒绝按 email/username 猜测用户"
                .to_string(),
        );
    }
    Ok(())
}

const IMPORTED_CREDENTIAL_TOMBSTONE_PREFIX: &str = "$aether-import-revoked$";

pub(super) fn imported_credential_tombstone(identity: &str) -> String {
    let digest = format!("{:x}", Sha256::digest(identity.as_bytes()));
    let digest_length = 64usize.saturating_sub(IMPORTED_CREDENTIAL_TOMBSTONE_PREFIX.len());
    format!(
        "{IMPORTED_CREDENTIAL_TOMBSTONE_PREFIX}{}",
        &digest[..digest_length]
    )
}

pub(super) fn imported_api_key_tombstone(api_key_id: &str) -> String {
    imported_credential_tombstone(&format!("api-key-id:{api_key_id}"))
}

pub(super) fn imported_api_key_id_for_mode(
    source_api_key_id: Option<&str>,
    mode: SystemImportMode,
) -> String {
    if mode.is_rollback_checkpoint() {
        if let Some(source_api_key_id) = source_api_key_id {
            return source_api_key_id.to_string();
        }
    }
    Uuid::new_v4().to_string()
}

pub(super) fn imported_password_tombstone() -> String {
    imported_credential_tombstone(&format!("password:{}", Uuid::new_v4()))
}

pub(super) fn resolve_imported_password_hash(
    user: &Map<String, Value>,
    users_export_version: (u32, u32),
    mode: SystemImportMode,
) -> Result<Option<String>, String> {
    if users_export_version >= (1, 6) && user.contains_key("password_hash") {
        return Err("用户数据 1.6+ 不允许包含 password_hash 凭据字段".to_string());
    }
    let password_hash = imported_optional_string(user.get("password_hash"))?;
    if !mode.restores_credentials() {
        return Ok(password_hash.map(|_| imported_password_tombstone()));
    }
    if password_hash
        .as_deref()
        .is_some_and(|value| !aether_data_runtime::repository::users::is_valid_bcrypt_hash(value))
    {
        return Err("恢复备份中的 password_hash 不是有效的 bcrypt 哈希".to_string());
    }
    Ok(password_hash)
}

pub(super) fn imported_optional_bool(value: Option<&Value>) -> Result<Option<bool>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        _ => Err("字段必须是布尔值".to_string()),
    }
}

pub(super) fn imported_optional_i32(
    value: Option<&Value>,
    field_name: &str,
) -> Result<Option<i32>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => number
            .as_i64()
            .ok_or_else(|| format!("{field_name} 必须是整数"))
            .and_then(|value| i32::try_from(value).map_err(|_| format!("{field_name} 超出范围")))
            .map(Some),
        _ => Err(format!("{field_name} 必须是整数")),
    }
}

pub(super) fn imported_optional_u64(
    value: Option<&Value>,
    field_name: &str,
) -> Result<Option<u64>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => number
            .as_u64()
            .ok_or_else(|| format!("{field_name} 必须是非负整数"))
            .map(Some),
        _ => Err(format!("{field_name} 必须是非负整数")),
    }
}

pub(super) fn validate_imported_u64_storage(value: u64, field_name: &str) -> Result<(), String> {
    i64::try_from(value)
        .map(|_| ())
        .map_err(|_| format!("{field_name} 超出数据库整数范围"))
}

pub(super) fn validate_imported_request_count(value: u64, field_name: &str) -> Result<(), String> {
    i32::try_from(value)
        .map(|_| ())
        .map_err(|_| format!("{field_name} 超出数据库请求计数范围"))
}

pub(super) fn validate_imported_timestamp(value: u64, field_name: &str) -> Result<(), String> {
    validate_imported_u64_storage(value, field_name)?;
    chrono::DateTime::<chrono::Utc>::from_timestamp(value as i64, 0)
        .map(|_| ())
        .ok_or_else(|| format!("{field_name} 超出数据库时间范围"))
}

pub(super) fn validate_imported_decimal_storage(
    value: f64,
    field_name: &str,
) -> Result<(), String> {
    if !value.is_finite() {
        return Err(format!("{field_name} 必须是有限数值"));
    }
    // PostgreSQL persists imported monetary values as NUMERIC(20,8).
    if value.abs() >= 1_000_000_000_000.0 {
        return Err(format!("{field_name} 超出数据库金额范围"));
    }
    Ok(())
}

pub(super) fn imported_optional_f64(
    value: Option<&Value>,
    field_name: &str,
) -> Result<Option<f64>, String> {
    let parsed = match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => number
            .as_f64()
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("{field_name} 必须是有限数值"))
            .map(Some),
        Some(Value::String(value)) => value
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("{field_name} 必须是有限数值"))
            .map(Some),
        _ => Err(format!("{field_name} 必须是有限数值")),
    }?;
    if let Some(value) = parsed {
        validate_imported_decimal_storage(value, field_name)?;
    }
    Ok(parsed)
}

pub(super) fn imported_optional_json_object(
    value: Option<&Value>,
    field_name: &str,
) -> Result<Option<Value>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(map)) => Ok(Some(Value::Object(map.clone()))),
        _ => Err(format!("{field_name} 必须是对象")),
    }
}

pub(super) fn imported_optional_value(value: Option<&Value>) -> Option<Value> {
    value.cloned().filter(|value| !value.is_null())
}

fn imported_optional_list_policy_mode(
    value: Option<&Value>,
    field_name: &str,
) -> Result<Option<String>, String> {
    let Some(value) = imported_optional_string(value)? else {
        return Ok(None);
    };
    let value = value.to_ascii_lowercase();
    normalize_admin_list_policy_mode(&value)
        .map(Some)
        .map_err(|_| format!("{field_name} 不合法"))
}

fn imported_optional_rate_limit_policy_mode(
    value: Option<&Value>,
    field_name: &str,
) -> Result<Option<String>, String> {
    let Some(value) = imported_optional_string(value)? else {
        return Ok(None);
    };
    let value = value.to_ascii_lowercase();
    normalize_admin_rate_limit_policy_mode(&value)
        .map(Some)
        .map_err(|_| format!("{field_name} 不合法"))
}

fn legacy_imported_list_policy_mode(values: &Option<Vec<String>>) -> String {
    if values.as_ref().is_some_and(|items| !items.is_empty()) {
        "specific".to_string()
    } else {
        "unrestricted".to_string()
    }
}

fn legacy_imported_rate_limit_policy_mode(value: Option<i32>) -> String {
    if value.is_some() {
        "custom".to_string()
    } else {
        "system".to_string()
    }
}

pub(super) fn imported_user_list_policy_mode(
    object: &Map<String, Value>,
    mode_field: &str,
    value_field: &str,
    values: &Option<Vec<String>>,
) -> Result<Option<String>, String> {
    imported_optional_list_policy_mode(object.get(mode_field), mode_field).map(|mode| {
        mode.or_else(|| {
            object
                .contains_key(value_field)
                .then(|| legacy_imported_list_policy_mode(values))
        })
    })
}

pub(super) fn imported_user_rate_limit_policy_mode(
    object: &Map<String, Value>,
    mode_field: &str,
    value_field: &str,
    value: Option<i32>,
) -> Result<Option<String>, String> {
    imported_optional_rate_limit_policy_mode(object.get(mode_field), mode_field).map(|mode| {
        mode.or_else(|| {
            object
                .contains_key(value_field)
                .then(|| legacy_imported_rate_limit_policy_mode(value))
        })
    })
}

pub(super) fn insert_imported_id_mapping(
    mappings: &mut BTreeMap<String, String>,
    source_id: String,
    target_id: String,
    field_name: &str,
) -> Result<(), String> {
    if mappings.contains_key(&source_id) {
        return Err(format!("{field_name} 在导入文档中重复: {source_id}"));
    }
    mappings.insert(source_id, target_id);
    Ok(())
}

pub(super) fn imported_export_day_unix_secs(exported_at: Option<&Value>) -> u64 {
    imported_optional_string(exported_at)
        .ok()
        .flatten()
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(&value).ok())
        .map(|value| unix_day_start_secs(value.timestamp()))
        .unwrap_or_else(|| unix_day_start_secs(chrono::Utc::now().timestamp()))
}

fn unix_day_start_secs(timestamp: i64) -> u64 {
    let timestamp = timestamp.max(0) as u64;
    timestamp - (timestamp % 86_400)
}

pub(super) fn imported_rfc3339_to_unix_secs(
    value: Option<&Value>,
    field_name: &str,
) -> Result<Option<u64>, String> {
    let Some(value) = imported_optional_string(value)? else {
        return Ok(None);
    };
    let parsed_timestamp = chrono::DateTime::parse_from_rfc3339(&value)
        .map(|parsed| parsed.timestamp())
        .or_else(|_| {
            chrono::NaiveDateTime::parse_from_str(&value, "%Y-%m-%dT%H:%M:%S%.f")
                .map(|parsed| parsed.and_utc().timestamp())
        })
        .map_err(|_| format!("{field_name} 必须是 RFC3339 时间"))?;
    Ok(Some(parsed_timestamp.max(0) as u64))
}

pub(super) fn imported_string_list_from_value(
    value: Option<&Value>,
    field_name: &str,
) -> Result<Option<Vec<String>>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    match value {
        Value::Null => Ok(None),
        Value::Array(items) => Ok(Some(
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned)
                .collect(),
        )),
        _ => Err(format!("{field_name} 必须是字符串列表")),
    }
}

pub(super) fn normalize_imported_user_string_list(
    object: &Map<String, Value>,
    field_name: &str,
) -> Result<Option<Vec<String>>, String> {
    normalize_admin_user_string_list(
        imported_string_list_from_value(object.get(field_name), field_name)?,
        field_name,
    )
}

pub(super) fn normalize_imported_user_api_formats(
    object: &Map<String, Value>,
    field_name: &str,
) -> Result<Option<Vec<String>>, String> {
    normalize_admin_user_api_formats(imported_string_list_from_value(
        object.get(field_name),
        field_name,
    )?)
}

fn imported_ip_rules_field<'a>(
    object: &'a Map<String, Value>,
) -> (&'static str, Option<&'a Value>) {
    if let Some(value) = object.get("ip_rules") {
        ("ip_rules", Some(value))
    } else {
        ("allowed_ips", object.get("allowed_ips"))
    }
}

pub(super) fn imported_ip_rules_present(object: &Map<String, Value>) -> bool {
    object.contains_key("ip_rules") || object.contains_key("allowed_ips")
}

pub(super) fn normalize_imported_user_ip_rules(
    object: &Map<String, Value>,
) -> Result<Option<Vec<String>>, String> {
    let (field_name, value) = imported_ip_rules_field(object);
    normalize_admin_user_ip_rules(imported_string_list_from_value(value, field_name)?)
}

pub(super) fn build_imported_user_group_record(
    group: &Map<String, Value>,
    field_name: &str,
) -> Result<
    (
        Option<String>,
        String,
        aether_data_runtime::repository::users::UpsertUserGroupRecord,
    ),
    String,
> {
    let export_id = imported_optional_string(group.get("id"))?;
    let name = imported_optional_string(group.get("name"))?
        .ok_or_else(|| format!("{field_name}.name 不能为空"))?;
    let name = aether_data_runtime::repository::users::normalize_user_group_name(&name);
    if name.is_empty() {
        return Err(format!("{field_name}.name 不能为空"));
    }
    let description = imported_optional_string(group.get("description"))?;
    let allowed_providers = normalize_imported_user_string_list(group, "allowed_providers")?;
    let allowed_api_formats = normalize_imported_user_api_formats(group, "allowed_api_formats")?;
    let allowed_models = normalize_imported_user_string_list(group, "allowed_models")?;
    let rate_limit = imported_optional_i32(group.get("rate_limit"), "rate_limit")?;

    let allowed_providers_mode = imported_optional_list_policy_mode(
        group.get("allowed_providers_mode"),
        "allowed_providers_mode",
    )?
    .unwrap_or_else(|| {
        if group.contains_key("allowed_providers") {
            legacy_imported_list_policy_mode(&allowed_providers)
        } else {
            "inherit".to_string()
        }
    });
    let allowed_api_formats_mode = imported_optional_list_policy_mode(
        group.get("allowed_api_formats_mode"),
        "allowed_api_formats_mode",
    )?
    .unwrap_or_else(|| {
        if group.contains_key("allowed_api_formats") {
            legacy_imported_list_policy_mode(&allowed_api_formats)
        } else {
            "inherit".to_string()
        }
    });
    let allowed_models_mode = imported_optional_list_policy_mode(
        group.get("allowed_models_mode"),
        "allowed_models_mode",
    )?
    .unwrap_or_else(|| {
        if group.contains_key("allowed_models") {
            legacy_imported_list_policy_mode(&allowed_models)
        } else {
            "inherit".to_string()
        }
    });
    let rate_limit_mode =
        imported_optional_rate_limit_policy_mode(group.get("rate_limit_mode"), "rate_limit_mode")?
            .unwrap_or_else(|| {
                if group.contains_key("rate_limit") {
                    legacy_imported_rate_limit_policy_mode(rate_limit)
                } else {
                    "inherit".to_string()
                }
            });

    let normalized_name = name.to_ascii_lowercase();

    Ok((
        export_id,
        normalized_name,
        aether_data_runtime::repository::users::UpsertUserGroupRecord {
            name,
            description,
            priority: 0,
            allowed_providers,
            allowed_providers_mode,
            allowed_api_formats,
            allowed_api_formats_mode,
            allowed_models,
            allowed_models_mode,
            rate_limit,
            rate_limit_mode,
        },
    ))
}

pub(super) fn resolve_imported_user_group_ids(
    user: &Map<String, Value>,
    imported_group_id_map: &BTreeMap<String, String>,
    imported_group_name_map: &BTreeMap<String, String>,
    groups_by_name: &BTreeMap<String, aether_data_runtime::repository::users::StoredUserGroup>,
) -> Result<Vec<String>, String> {
    let raw_group_ids =
        imported_string_list_from_value(user.get("group_ids"), "group_ids")?.unwrap_or_default();
    let raw_group_names = imported_string_list_from_value(user.get("group_names"), "group_names")?
        .unwrap_or_default();
    let mut group_ids = BTreeSet::new();
    for raw_group_id in raw_group_ids {
        if let Some(group_id) = imported_group_id_map.get(&raw_group_id) {
            group_ids.insert(group_id.clone());
            continue;
        }
        group_ids.insert(raw_group_id);
    }
    for raw_group_name in raw_group_names {
        let normalized_name =
            aether_data_runtime::repository::users::normalize_user_group_name(&raw_group_name)
                .to_ascii_lowercase();
        if normalized_name.is_empty() {
            continue;
        }
        if let Some(group_id) = imported_group_name_map.get(&normalized_name) {
            group_ids.insert(group_id.clone());
            continue;
        }
        if let Some(group) = groups_by_name.get(&normalized_name) {
            group_ids.insert(group.id.clone());
        }
    }
    Ok(group_ids.into_iter().collect())
}

impl<'a> AdminAppState<'a> {
    pub(super) fn resolve_imported_system_user_api_key_material(
        &self,
        key: &Map<String, Value>,
        users_export_version: (u32, u32),
        mode: SystemImportMode,
    ) -> Result<Option<ImportedApiKeyMaterial>, String> {
        let source_api_key_id = imported_optional_string(key.get("api_key_id"))?;
        let plaintext_key = imported_optional_string(key.get("key"))?;
        let key_hash = imported_optional_string(key.get("key_hash"))?;
        let key_encrypted = imported_optional_string(key.get("key_encrypted"))?;

        if users_export_version >= (1, 6) {
            if key.contains_key("key")
                || key.contains_key("key_hash")
                || key.contains_key("key_encrypted")
            {
                return Err(
                    "用户数据 1.6+ 不允许包含 key、key_hash 或 key_encrypted 凭据字段".to_string(),
                );
            }
            let credential_state = imported_optional_string(key.get("credential_state"))?;
            if credential_state.as_deref() != Some("not_exported") {
                return Err(
                    "用户数据 1.6+ API Key 必须标记 credential_state=not_exported".to_string(),
                );
            }
            let source_api_key_id = source_api_key_id
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "用户数据 1.6+ API Key 必须包含 api_key_id".to_string())?;
            return Ok(Some(ImportedApiKeyMaterial {
                key_hash: imported_credential_tombstone(&format!("api-key-id:{source_api_key_id}")),
                key_plaintext: None,
            }));
        }

        if mode.restores_credentials() {
            let key_hash = key_hash
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "恢复备份中的 API Key 必须包含 key_hash".to_string())?;
            if key_hash.len() != 64
                || !key_hash
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            {
                return Err("恢复备份中的 key_hash 必须是规范的小写 SHA-256 十六进制".to_string());
            }
            if plaintext_key.is_some() && key_encrypted.is_some() {
                return Err("恢复备份中的 API Key 不能同时包含 key 和 key_encrypted".to_string());
            }
            let plaintext = match (plaintext_key, key_encrypted) {
                (Some(plaintext), None) => Some(plaintext),
                (None, Some(ciphertext)) => Some(
                    self.decrypt_catalog_secret_with_fallbacks(&ciphertext)
                        .ok_or_else(|| {
                            "恢复备份中的 API Key 旧密文无法使用当前或历史数据密钥解密".to_string()
                        })?,
                ),
                (None, None) => None,
                (Some(_), Some(_)) => unreachable!(),
            };
            if let Some(plaintext) = plaintext.as_deref() {
                if hash_admin_user_api_key(plaintext) != key_hash {
                    return Err("恢复备份中的 API Key 明文与 key_hash 不匹配".to_string());
                }
            }
            return Ok(Some(ImportedApiKeyMaterial {
                key_hash,
                key_plaintext: plaintext,
            }));
        }

        let identity = source_api_key_id
            .map(|value| format!("api-key-id:{value}"))
            .or_else(|| key_hash.map(|value| format!("legacy-key-hash:{value}")))
            .or_else(|| plaintext_key.map(|value| format!("legacy-key:{value}")))
            .or_else(|| key_encrypted.map(|value| format!("legacy-key-encrypted:{value}")));
        Ok(identity.map(|identity| ImportedApiKeyMaterial {
            key_hash: imported_credential_tombstone(&identity),
            key_plaintext: None,
        }))
    }
}
