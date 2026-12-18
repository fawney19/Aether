//! Compensate the mutations recorded for this invocation, including standalone user imports.
use super::super::AdminAppState;
use super::{
    AggregateMutationJournal, ExistingApiKeyMutation, ExistingUserMutation, SystemImportMode,
};
use crate::GatewayError;
use aether_data_runtime::repository::wallet::WalletLookupKey;
use axum::body::Bytes;
use axum::http;
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[cfg(test)]
fn synthetic_rollback_export_row(
    auth: &aether_data_runtime::repository::users::StoredUserAuthRecord,
    model_capability_settings: Option<Value>,
    feature_settings: Option<Value>,
) -> Result<aether_data_runtime::repository::users::StoredUserExportRow, GatewayError> {
    aether_data_runtime::repository::users::StoredUserExportRow::new(
        auth.id.clone(),
        auth.email.clone(),
        auth.email_verified,
        auth.username.clone(),
        auth.password_hash.clone(),
        auth.role.clone(),
        auth.auth_source.clone(),
        auth.allowed_providers.clone().map(Value::from),
        auth.allowed_api_formats.clone().map(Value::from),
        auth.allowed_models.clone().map(Value::from),
        None,
        model_capability_settings,
        auth.is_active,
    )
    .map(|row| row.with_feature_settings(feature_settings))
    .and_then(|row| {
        row.with_policy_modes(
            auth.allowed_providers_mode.clone(),
            auth.allowed_api_formats_mode.clone(),
            auth.allowed_models_mode.clone(),
            "system".to_string(),
        )
    })
    .map_err(|err| GatewayError::Internal(err.to_string()))
}

/// Result of compensating config rows created by one aggregate import.  LDAP is tracked
/// separately because its checkpoint restore can overwrite a configuration written by another
/// admin while the import was running.
struct ConfigCleanupOutcome {
    result: Result<(), GatewayError>,
    skip_ldap_restore: bool,
}

pub(super) fn build_aggregate_rollback_body(
    checkpoint: &Value,
    is_config: bool,
) -> Result<Bytes, GatewayError> {
    build_aggregate_rollback_body_with_options(checkpoint, is_config, false)
}

/// Build the user half of an aggregate rollback without carrying wallet data.
/// Wallet rows are compensated through the journal's owner-checked CAS path;
/// feeding the checkpoint wallet fields back through the regular importer
/// would otherwise perform an unconditional overwrite and could erase a
/// concurrent recharge or adjustment.
pub(super) fn build_aggregate_users_rollback_body(
    checkpoint: &Value,
) -> Result<Bytes, GatewayError> {
    let mut object = checkpoint.as_object().cloned().ok_or_else(|| {
        GatewayError::Internal("aggregate rollback checkpoint must be a JSON object".to_string())
    })?;
    object.insert("merge_mode".to_string(), json!("overwrite"));

    // Usage aggregates and denormalized counters are runtime state. Replaying them during
    // compensation could erase requests completed while the failed import was running.
    object.remove("usage_aggregates");

    if let Some(users) = object.get_mut("users") {
        let Value::Array(users) = users else {
            return Err(GatewayError::Internal(
                "aggregate users rollback checkpoint users must be an array".to_string(),
            ));
        };
        for (index, user) in users.iter_mut().enumerate() {
            let Some(user) = user.as_object_mut() else {
                return Err(GatewayError::Internal(format!(
                    "aggregate users rollback checkpoint users[{index}] must be an object"
                )));
            };
            user.remove("request_count");
            user.remove("total_tokens");
            user.remove("wallet");
            if let Some(api_keys) = user.get_mut("api_keys") {
                let Value::Array(api_keys) = api_keys else {
                    return Err(GatewayError::Internal(format!(
                        "aggregate users rollback checkpoint users[{index}].api_keys must be an array"
                    )));
                };
                for (key_index, api_key) in api_keys.iter_mut().enumerate() {
                    let Some(api_key) = api_key.as_object_mut() else {
                        return Err(GatewayError::Internal(format!(
                            "aggregate users rollback checkpoint users[{index}].api_keys[{key_index}] must be an object"
                        )));
                    };
                    api_key.remove("total_requests");
                    api_key.remove("total_tokens");
                    api_key.remove("total_cost_usd");
                    api_key.remove("wallet");
                }
            }
        }
    }

    if let Some(standalone_keys) = object.get_mut("standalone_keys") {
        let Value::Array(standalone_keys) = standalone_keys else {
            return Err(GatewayError::Internal(
                "aggregate users rollback checkpoint standalone_keys must be an array".to_string(),
            ));
        };
        for (index, key) in standalone_keys.iter_mut().enumerate() {
            let Some(key) = key.as_object_mut() else {
                return Err(GatewayError::Internal(format!(
                    "aggregate users rollback checkpoint standalone_keys[{index}] must be an object"
                )));
            };
            key.remove("total_requests");
            key.remove("total_tokens");
            key.remove("total_cost_usd");
            key.remove("wallet");
        }
    }

    serde_json::to_vec(&Value::Object(object))
        .map(Bytes::from)
        .map_err(|err| {
            GatewayError::Internal(format!(
                "serialize aggregate users rollback checkpoint: {err}"
            ))
        })
}

pub(super) fn build_aggregate_rollback_body_with_options(
    checkpoint: &Value,
    is_config: bool,
    skip_ldap_config: bool,
) -> Result<Bytes, GatewayError> {
    let mut object = checkpoint.as_object().cloned().ok_or_else(|| {
        GatewayError::Internal("aggregate rollback checkpoint must be a JSON object".to_string())
    })?;
    object.insert("merge_mode".to_string(), json!("overwrite"));
    if is_config {
        // Proxy nodes are deployment-local and are deliberately not restored by the admin
        // config importer. Excluding them also prevents a rollback from changing local routing
        // resources while it is restoring the portable catalog.
        object.insert("proxy_nodes".to_string(), Value::Array(Vec::new()));
        if skip_ldap_config {
            // A failed owner-checked LDAP delete means another writer may have changed or
            // recreated the row. Missing the field makes the config importer leave that row
            // untouched while still restoring every unrelated config section.
            object.remove("ldap_config");
        }
    }
    serde_json::to_vec(&Value::Object(object))
        .map(Bytes::from)
        .map_err(|err| {
            GatewayError::Internal(format!("serialize aggregate rollback checkpoint: {err}"))
        })
}

fn aggregate_rollback_failure(
    phase: &str,
    original_kind: &'static str,
    rollback: GatewayError,
) -> GatewayError {
    let rollback_kind = gateway_error_kind(&rollback);
    tracing::error!(
        phase,
        original_kind,
        rollback_kind,
        "aggregate system import failed and compensation failed"
    );
    GatewayError::Internal(format!(
        "aggregate system import compensation failed in {phase}"
    ))
}

fn gateway_error_kind(error: &GatewayError) -> &'static str {
    match error {
        GatewayError::UpstreamUnavailable { .. } => "upstream_unavailable",
        GatewayError::ControlUnavailable { .. } => "control_unavailable",
        GatewayError::LocalExecutionPlanningTimeout { .. } => "planning_timeout",
        GatewayError::AdmissionTimeout { .. } => "admission_timeout",
        GatewayError::Client { .. } => "client",
        GatewayError::PlanUsageLimited(_) => "plan_usage_limited",
        GatewayError::LastActiveAdminUpdateDenied => "last_admin_update_denied",
        GatewayError::LastActiveAdminDeleteDenied => "last_admin_delete_denied",
        GatewayError::Internal(_) => "internal",
    }
}

pub(super) fn aggregate_rollback_error(
    phase: &str,
    original: GatewayError,
    rollback: GatewayError,
) -> GatewayError {
    aggregate_rollback_failure(phase, gateway_error_kind(&original), rollback)
}

pub(super) fn aggregate_rollback_http_error(
    phase: &str,
    original: &(http::StatusCode, Value),
    rollback: GatewayError,
) -> GatewayError {
    let original_kind = if original.0.is_client_error() {
        "http_client_error"
    } else {
        "http_server_error"
    };
    aggregate_rollback_failure(phase, original_kind, rollback)
}

fn combine_rollback_results(
    first: Result<(), GatewayError>,
    second: Result<(), GatewayError>,
    phase: &str,
) -> Result<(), GatewayError> {
    match (first, second) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
        (Err(_), Err(_)) => Err(GatewayError::Internal(format!(
            "multiple aggregate rollback operations failed in {phase}"
        ))),
    }
}

impl<'a> AdminAppState<'a> {
    /// Restore a config checkpoint using overwrite semantics. A redacted checkpoint preserves
    /// existing encrypted values; a recovery checkpoint carries the original credentials.
    pub(super) async fn rollback_aggregate_config(
        &self,
        checkpoint: &Value,
        rollback_mode: SystemImportMode,
        mutation_journal: &AggregateMutationJournal,
    ) -> Result<(), GatewayError> {
        let cleanup_result = self.rollback_created_config(mutation_journal).await;
        let body = build_aggregate_rollback_body_with_options(
            checkpoint,
            true,
            cleanup_result.skip_ldap_restore,
        )?;
        let restore_result = match self
            .import_admin_system_config_with_mode(&body, rollback_mode, None)
            .await
        {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(_)) => Err(GatewayError::Internal(
                "aggregate config rollback rejected".to_string(),
            )),
            Err(error) => Err(error),
        };
        combine_rollback_results(cleanup_result.result, restore_result, "config")
    }

    async fn rollback_created_config(
        &self,
        journal: &AggregateMutationJournal,
    ) -> ConfigCleanupOutcome {
        let mut failures = Vec::new();
        let mut skip_ldap_restore = false;

        if let Some(expected) = journal.created_ldap_config.as_ref() {
            match self.delete_ldap_module_config_if_matches(expected).await {
                Ok(true) => {}
                Ok(false) => {
                    // Even if the follow-up read observes no row, another writer can create one
                    // between that read and the checkpoint restore. Skip LDAP restoration for
                    // every non-successful compare/delete result to avoid a TOCTOU overwrite.
                    skip_ldap_restore = true;
                    // A missing row means another cleanup attempt already removed it. If a row
                    // remains, however, it was changed concurrently and must not be deleted by
                    // an owner-blind rollback.
                    match self.get_ldap_module_config().await {
                        Ok(None) => {}
                        Ok(Some(_)) => failures.push(GatewayError::Internal(
                            "LDAP configuration changed during aggregate rollback".to_string(),
                        )),
                        Err(error) => failures.push(error),
                    }
                }
                Err(error) => {
                    skip_ldap_restore = true;
                    failures.push(error);
                }
            }
        }

        for (provider_id, model_id) in &journal.provider_model_ids {
            if let Err(error) = self
                .delete_admin_provider_model(provider_id, model_id)
                .await
            {
                failures.push(error);
            }
        }
        for (_, key_id) in &journal.provider_key_ids {
            if let Err(error) = self.delete_provider_catalog_key(key_id).await {
                failures.push(error);
            }
        }
        for (_, endpoint_id) in &journal.provider_endpoint_ids {
            if let Err(error) = self.delete_provider_catalog_endpoint(endpoint_id).await {
                failures.push(error);
            }
        }
        for provider_id in &journal.provider_ids {
            let endpoint_ids = journal
                .provider_endpoint_ids
                .iter()
                .filter(|(owner_id, _)| owner_id == provider_id)
                .map(|(_, id)| id.clone())
                .collect::<Vec<_>>();
            let key_ids = journal
                .provider_key_ids
                .iter()
                .filter(|(owner_id, _)| owner_id == provider_id)
                .map(|(_, id)| id.clone())
                .collect::<Vec<_>>();
            if let Err(error) = self
                .cleanup_deleted_provider_catalog_refs(provider_id, true, &endpoint_ids, &key_ids)
                .await
            {
                failures.push(error);
            }
            if let Err(error) = self
                .app()
                .delete_provider_catalog_provider(provider_id)
                .await
            {
                failures.push(error);
            }
        }
        for global_model_id in &journal.global_model_ids {
            if let Err(error) = self.delete_admin_global_model(global_model_id).await {
                failures.push(error);
            }
        }
        for provider_type in &journal.oauth_provider_types {
            match self
                .delete_oauth_provider_config_if_unlinked(provider_type)
                .await
            {
                Ok(_) => {}
                Err(error) => failures.push(error),
            }
        }
        for key in &journal.system_config_keys {
            if let Err(error) = self.delete_system_config_value(key).await {
                failures.push(error);
            }
        }

        let result = if failures.is_empty() {
            Ok(())
        } else {
            Err(GatewayError::Internal(format!(
                "aggregate config mutation cleanup failed for {} object(s)",
                failures.len()
            )))
        };
        ConfigCleanupOutcome {
            result,
            skip_ldap_restore,
        }
    }

    async fn rollback_created_users(
        &self,
        journal: &AggregateMutationJournal,
    ) -> Result<(), GatewayError> {
        let mut failures = Vec::new();
        let mut blocked_user_ids = BTreeSet::new();
        let mut blocked_api_key_ids = BTreeSet::new();

        // Remove wallets before their owning API keys/users. The owner predicate is part of the
        // delete operation, so a wallet cannot be detached and accidentally reclaimed by another
        // object between the journal lookup and compensation.
        for ((user_id, wallet_id), expected) in &journal.user_wallet_snapshots {
            match self
                .delete_wallet_if_snapshot_matches_and_unreferenced(
                    expected,
                    WalletLookupKey::UserId(user_id.as_str()),
                )
                .await
            {
                Ok(true) => {}
                Ok(false) => {
                    blocked_user_ids.insert(user_id.clone());
                    failures.push(GatewayError::Internal(format!(
                        "import rollback could not delete wallet {wallet_id} for user {user_id}"
                    )));
                }
                Err(error) => {
                    blocked_user_ids.insert(user_id.clone());
                    failures.push(error);
                }
            }
        }
        for ((api_key_id, wallet_id), expected) in &journal.api_key_wallet_snapshots {
            match self
                .delete_wallet_if_snapshot_matches_and_unreferenced(
                    expected,
                    WalletLookupKey::ApiKeyId(api_key_id.as_str()),
                )
                .await
            {
                Ok(true) => {}
                Ok(false) => {
                    blocked_api_key_ids.insert(api_key_id.clone());
                    if let Some((user_id, _)) = journal
                        .user_api_key_ids
                        .iter()
                        .find(|(_, candidate_api_key_id)| candidate_api_key_id == api_key_id)
                    {
                        // A failed API-key-wallet compensation also blocks
                        // deleting the owning user.  Otherwise the later
                        // user rollback can remove the key while leaving its
                        // funded wallet orphaned.
                        blocked_user_ids.insert(user_id.clone());
                    }
                    failures.push(GatewayError::Internal(format!(
                        "import rollback could not delete wallet {wallet_id} for API key {api_key_id}"
                    )));
                }
                Err(error) => {
                    blocked_api_key_ids.insert(api_key_id.clone());
                    if let Some((user_id, _)) = journal
                        .user_api_key_ids
                        .iter()
                        .find(|(_, candidate_api_key_id)| candidate_api_key_id == api_key_id)
                    {
                        blocked_user_ids.insert(user_id.clone());
                    }
                    failures.push(error);
                }
            }
        }
        for (user_id, api_key_id) in &journal.user_api_key_ids {
            if blocked_user_ids.contains(user_id) || blocked_api_key_ids.contains(api_key_id) {
                continue;
            }
            if let Err(error) = self.delete_user_api_key(user_id, api_key_id).await {
                failures.push(error);
            }
        }
        for api_key_id in &journal.standalone_api_key_ids {
            if blocked_api_key_ids.contains(api_key_id) {
                continue;
            }
            if let Err(error) = self.delete_standalone_api_key(api_key_id).await {
                failures.push(error);
            }
        }
        for user_id in &journal.user_ids {
            if blocked_user_ids.contains(user_id) {
                continue;
            }
            if let Err(error) = self
                .app()
                .rollback_provisional_auth_user_with_wallet(user_id, None)
                .await
            {
                failures.push(error);
            }
        }
        for group_id in &journal.user_group_ids {
            if let Err(error) = self.delete_user_group(group_id).await {
                failures.push(error);
            }
        }

        if failures.is_empty() {
            Ok(())
        } else {
            Err(GatewayError::Internal(format!(
                "aggregate user mutation cleanup failed for {} object(s)",
                failures.len()
            )))
        }
    }

    async fn rollback_existing_wallets(
        &self,
        journal: &AggregateMutationJournal,
    ) -> Result<(), GatewayError> {
        let mut failures = Vec::new();

        for ((user_id, wallet_id), mutation) in &journal.existing_user_wallets {
            let Some(after) = mutation.after.as_ref() else {
                failures.push(GatewayError::Internal(format!(
                    "import rollback has no verified post-state for existing user wallet {wallet_id} ({user_id})"
                )));
                continue;
            };
            match self
                .restore_wallet_if_snapshot_matches(
                    &mutation.before,
                    after,
                    WalletLookupKey::UserId(user_id.as_str()),
                )
                .await
            {
                Ok(true) => {}
                Ok(false) => failures.push(GatewayError::Internal(format!(
                    "import rollback wallet CAS conflict for user {user_id}, wallet {wallet_id}"
                ))),
                Err(error) => failures.push(error),
            }
        }

        for ((api_key_id, wallet_id), mutation) in &journal.existing_api_key_wallets {
            let Some(after) = mutation.after.as_ref() else {
                failures.push(GatewayError::Internal(format!(
                    "import rollback has no verified post-state for existing API-key wallet {wallet_id} ({api_key_id})"
                )));
                continue;
            };
            match self
                .restore_wallet_if_snapshot_matches(
                    &mutation.before,
                    after,
                    WalletLookupKey::ApiKeyId(api_key_id.as_str()),
                )
                .await
            {
                Ok(true) => {}
                Ok(false) => failures.push(GatewayError::Internal(format!(
                    "import rollback wallet CAS conflict for API key {api_key_id}, wallet {wallet_id}"
                ))),
                Err(error) => failures.push(error),
            }
        }

        if failures.is_empty() {
            Ok(())
        } else {
            Err(GatewayError::Internal(format!(
                "aggregate existing wallet rollback failed for {} object(s)",
                failures.len()
            )))
        }
    }

    pub(super) async fn capture_existing_user_mutation(
        &self,
        journal: &mut AggregateMutationJournal,
        user: &aether_data_runtime::repository::users::StoredUserAuthRecord,
    ) -> Result<(), GatewayError> {
        if journal.existing_users.contains_key(&user.id) {
            return Ok(());
        }
        let mut before_export = self.find_export_user_by_id(&user.id).await?;
        let before_model_capability_settings = self
            .app()
            .read_user_model_capability_settings(&user.id)
            .await?;
        let before_feature_settings = before_export
            .as_ref()
            .and_then(|record| record.feature_settings.clone())
            .or(self.app().read_user_feature_settings(&user.id).await?);
        #[cfg(test)]
        if before_export.is_none() {
            before_export = Some(synthetic_rollback_export_row(
                user,
                before_model_capability_settings.clone(),
                before_feature_settings.clone(),
            )?);
        }
        let mut before_group_ids = self
            .list_user_groups_for_user(&user.id)
            .await?
            .into_iter()
            .map(|group| group.id)
            .collect::<Vec<_>>();
        before_group_ids.sort();
        before_group_ids.dedup();
        // A role/active-state update revokes every key owned by the user. Capture those keys before
        // the first user write so a later import failure can restore them through their own CAS
        // path instead of leaving an unrelated key permanently disabled.
        let existing_api_keys = self
            .list_auth_api_key_export_records_by_user_ids(std::slice::from_ref(&user.id))
            .await?;
        for record in existing_api_keys {
            if record.is_standalone || record.user_id != user.id {
                continue;
            }
            let key = (user.id.clone(), record.api_key_id.clone());
            journal
                .existing_user_api_keys
                .entry(key)
                .or_insert_with(|| ExistingApiKeyMutation {
                    before: record.clone(),
                    after: record,
                });
        }
        journal.existing_users.insert(
            user.id.clone(),
            ExistingUserMutation {
                before_auth: user.clone(),
                after_auth: user.clone(),
                before_export: before_export.clone(),
                after_export: before_export,
                before_model_capability_settings: before_model_capability_settings.clone(),
                after_model_capability_settings: before_model_capability_settings,
                before_feature_settings: before_feature_settings.clone(),
                after_feature_settings: before_feature_settings,
                before_group_ids: before_group_ids.clone(),
                after_group_ids: before_group_ids,
            },
        );
        Ok(())
    }

    /// Refresh a journal entry after each successful user mutation. Keeping the latest
    /// post-state lets compensation recover even when a later setter in the same user fails.
    pub(super) async fn refresh_existing_user_mutation(
        &self,
        mutation_journal: Option<&mut AggregateMutationJournal>,
        user_id: &str,
    ) -> Result<(), GatewayError> {
        let Some(journal) = mutation_journal else {
            return Ok(());
        };
        if !journal.existing_users.contains_key(user_id) {
            return Ok(());
        }
        let Some(auth) = self.find_user_auth_by_id(user_id).await? else {
            return Ok(());
        };
        let security_state_changed = journal.existing_users.get(user_id).is_some_and(|mutation| {
            mutation.after_auth.role != auth.role || mutation.after_auth.is_active != auth.is_active
        });
        let model_capability_settings = self
            .app()
            .read_user_model_capability_settings(user_id)
            .await?;
        let mut export = self.find_export_user_by_id(user_id).await?;
        let feature_settings = export
            .as_ref()
            .and_then(|record| record.feature_settings.clone())
            .or(self.app().read_user_feature_settings(user_id).await?);
        #[cfg(test)]
        if export.is_none() {
            export = Some(synthetic_rollback_export_row(
                &auth,
                model_capability_settings.clone(),
                feature_settings.clone(),
            )?);
        }
        let mut group_ids = self
            .list_user_groups_for_user(user_id)
            .await?
            .into_iter()
            .map(|group| group.id)
            .collect::<Vec<_>>();
        group_ids.sort();
        group_ids.dedup();
        if let Some(mutation) = journal.existing_users.get_mut(user_id) {
            mutation.after_auth = auth;
            mutation.after_export = export;
            mutation.after_model_capability_settings = model_capability_settings;
            mutation.after_feature_settings = feature_settings;
            mutation.after_group_ids = group_ids;
        }
        if security_state_changed {
            // The user CAS revokes all active API keys in the same database transaction. Refresh
            // the post-state of every pre-captured key so the later key CAS can undo that exact
            // revocation while still refusing any key changed by another writer.
            for record in self
                .list_auth_api_key_export_records_by_user_ids(&[user_id.to_string()])
                .await?
            {
                if record.is_standalone || record.user_id != user_id {
                    continue;
                }
                if let Some(key_mutation) = journal
                    .existing_user_api_keys
                    .get_mut(&(user_id.to_string(), record.api_key_id.clone()))
                {
                    key_mutation.after = record;
                }
            }
        }
        Ok(())
    }

    pub(super) async fn refresh_existing_api_key_mutation(
        &self,
        mutation_journal: Option<&mut AggregateMutationJournal>,
        user_id: Option<&str>,
        api_key_id: &str,
        standalone: bool,
    ) -> Result<(), GatewayError> {
        let Some(journal) = mutation_journal else {
            return Ok(());
        };
        let record = if standalone {
            self.find_auth_api_key_export_standalone_record_by_id(api_key_id)
                .await?
        } else {
            self.list_auth_api_key_export_records_by_ids(&[api_key_id.to_string()])
                .await?
                .into_iter()
                .find(|record| {
                    !record.is_standalone
                        && user_id.is_none_or(|expected| record.user_id == expected)
                })
        };
        let Some(record) = record else {
            return Ok(());
        };
        if standalone {
            if let Some(mutation) = journal.existing_standalone_api_keys.get_mut(api_key_id) {
                mutation.after = record;
            }
        } else if let Some(user_id) = user_id {
            if let Some(mutation) = journal
                .existing_user_api_keys
                .get_mut(&(user_id.to_string(), api_key_id.to_string()))
            {
                mutation.after = record;
            }
        }
        Ok(())
    }

    async fn rollback_existing_user_groups(
        &self,
        journal: &AggregateMutationJournal,
    ) -> Result<(), GatewayError> {
        let mut failures = Vec::new();
        for (group_id, mutation) in &journal.existing_user_groups {
            if mutation.before == mutation.after {
                continue;
            }
            match self
                .restore_user_group_if_matches(&mutation.after, &mutation.before)
                .await
            {
                Ok(true) => {}
                Ok(false) => {
                    tracing::warn!(
                        group_id,
                        "skipping missing or concurrently changed user group rollback"
                    );
                }
                Err(error) => failures.push(error),
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(GatewayError::Internal(format!(
                "existing user group rollback failed for {} object(s)",
                failures.len()
            )))
        }
    }

    async fn rollback_existing_users(
        &self,
        journal: &AggregateMutationJournal,
    ) -> Result<(), GatewayError> {
        let mut failures = Vec::new();
        for (user_id, mutation) in &journal.existing_users {
            let before = &mutation.before_auth;
            let after = &mutation.after_auth;
            // Passwords are intentionally excluded from the aggregate CAS because a nullable
            // password hash has its own compare-and-write operation below.
            let auth_state_changed = !before.matches_restore_state(after);
            let export_state_changed = match (&mutation.before_export, &mutation.after_export) {
                (Some(before_export), Some(after_export)) => {
                    !before_export.matches_restore_state(after_export)
                        || before_export.rate_limit != after_export.rate_limit
                        || before_export.rate_limit_mode != after_export.rate_limit_mode
                }
                (None, None) => false,
                _ => true,
            };
            let model_settings_changed = mutation.before_model_capability_settings
                != mutation.after_model_capability_settings;
            let feature_settings_changed =
                mutation.before_feature_settings != mutation.after_feature_settings;

            if auth_state_changed
                || export_state_changed
                || model_settings_changed
                || feature_settings_changed
            {
                let restore_result = match (&mutation.after_export, &mutation.before_export) {
                    (Some(expected_export), Some(restored_export)) => {
                        self.restore_local_auth_user_state_if_matches(
                            after,
                            before,
                            expected_export,
                            restored_export,
                            mutation.after_model_capability_settings.as_ref(),
                            mutation.before_model_capability_settings.clone(),
                            mutation.after_feature_settings.as_ref(),
                            mutation.before_feature_settings.clone(),
                        )
                        .await
                    }
                    _ => {
                        tracing::warn!(
                            user_id,
                            "skipping user state rollback because export snapshot is unavailable"
                        );
                        Ok(false)
                    }
                };
                match restore_result {
                    Ok(true) => {}
                    Ok(false) => {
                        tracing::warn!(
                            user_id,
                            "skipping concurrently changed user state rollback"
                        );
                    }
                    Err(error) => failures.push(error),
                }
            }

            if before.password_hash != after.password_hash {
                match self
                    .restore_local_auth_user_password_hash_if_matches(
                        user_id,
                        after.password_hash.as_deref(),
                        before.password_hash.clone(),
                        chrono::Utc::now(),
                    )
                    .await
                {
                    Ok(true) => {}
                    Ok(false) => {
                        tracing::warn!(user_id, "skipping concurrently changed user password");
                    }
                    Err(error) => failures.push(error),
                }
            }
            if mutation.before_group_ids != mutation.after_group_ids {
                match self
                    .restore_user_groups_if_matches(
                        user_id,
                        &mutation.after_group_ids,
                        &mutation.before_group_ids,
                    )
                    .await
                {
                    Ok(true) => {}
                    Ok(false) => {
                        tracing::warn!(
                            user_id,
                            "skipping concurrently changed user groups rollback"
                        );
                    }
                    Err(error) => failures.push(error),
                }
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(GatewayError::Internal(format!(
                "existing user rollback failed for {} object(s)",
                failures.len()
            )))
        }
    }

    async fn rollback_existing_api_keys(
        &self,
        journal: &AggregateMutationJournal,
    ) -> Result<(), GatewayError> {
        let mut failures = Vec::new();
        for ((user_id, api_key_id), mutation) in &journal.existing_user_api_keys {
            self.rollback_one_existing_api_key(
                Some(user_id),
                api_key_id,
                false,
                mutation,
                &mut failures,
            )
            .await?;
        }
        for (api_key_id, mutation) in &journal.existing_standalone_api_keys {
            self.rollback_one_existing_api_key(None, api_key_id, true, mutation, &mut failures)
                .await?;
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(GatewayError::Internal(format!(
                "existing API key rollback failed for {} object(s)",
                failures.len()
            )))
        }
    }

    async fn rollback_one_existing_api_key(
        &self,
        user_id: Option<&str>,
        api_key_id: &str,
        standalone: bool,
        mutation: &ExistingApiKeyMutation,
        failures: &mut Vec<GatewayError>,
    ) -> Result<(), GatewayError> {
        let _ = (user_id, standalone);
        if mutation.before == mutation.after {
            return Ok(());
        }

        match self
            .restore_api_key_if_matches(&mutation.after, &mutation.before)
            .await
        {
            Ok(true) => {}
            Ok(false) => {
                tracing::warn!(
                    api_key_id,
                    "skipping API key rollback after deletion, identity, or concurrent-state conflict"
                );
            }
            Err(error) => failures.push(error),
        }
        Ok(())
    }

    /// Compensate only objects touched by this import, then restore config. Replaying the whole
    /// user checkpoint is intentionally avoided because it could overwrite a concurrent admin
    /// change made after the import wrote a row.
    pub(super) async fn rollback_aggregate_import(
        &self,
        config_checkpoint: &Value,
        _users_checkpoint: &Value,
        _operator_id: Option<&str>,
        rollback_mode: SystemImportMode,
        mutation_journal: &AggregateMutationJournal,
    ) -> Result<(), GatewayError> {
        let cleanup_result = self.rollback_created_users(mutation_journal).await;
        let existing_wallet_result = self.rollback_existing_wallets(mutation_journal).await;
        let existing_users_result = self.rollback_existing_users(mutation_journal).await;
        let existing_groups_result = self.rollback_existing_user_groups(mutation_journal).await;
        let existing_api_keys_result = self.rollback_existing_api_keys(mutation_journal).await;
        let config_result = self
            .rollback_aggregate_config(config_checkpoint, rollback_mode, mutation_journal)
            .await;
        let restore_result = combine_rollback_results(
            existing_users_result,
            existing_groups_result,
            "aggregate existing users/groups",
        );
        let restore_result = combine_rollback_results(
            existing_api_keys_result,
            restore_result,
            "aggregate existing API keys",
        );
        let restore_result = combine_rollback_results(restore_result, config_result, "aggregate");
        let restore_result =
            combine_rollback_results(existing_wallet_result, restore_result, "aggregate wallets");
        combine_rollback_results(cleanup_result, restore_result, "aggregate")
    }

    /// Interactive and standalone recovery imports do not have the aggregate config checkpoint
    /// available to their caller. Compensate rows created by this invocation and restore existing
    /// rows only when their mutable fields still match the recorded post-state.
    pub(super) async fn finish_standalone_users_import(
        &self,
        result: Result<Result<Value, (http::StatusCode, Value)>, GatewayError>,
        mutation_journal: &AggregateMutationJournal,
    ) -> Result<Result<Value, (http::StatusCode, Value)>, GatewayError> {
        match result {
            Ok(Ok(payload)) => Ok(Ok(payload)),
            Ok(Err(original)) => match self
                .rollback_standalone_users_mutations(mutation_journal)
                .await
            {
                Ok(()) => Ok(Err(original)),
                Err(rollback_error) => Err(aggregate_rollback_http_error(
                    "用户阶段",
                    &original,
                    rollback_error,
                )),
            },
            Err(original) => match self
                .rollback_standalone_users_mutations(mutation_journal)
                .await
            {
                Ok(()) => Err(original),
                Err(rollback_error) => Err(aggregate_rollback_error(
                    "用户阶段",
                    original,
                    rollback_error,
                )),
            },
        }
    }

    async fn rollback_standalone_users_mutations(
        &self,
        mutation_journal: &AggregateMutationJournal,
    ) -> Result<(), GatewayError> {
        // Run both compensations even when one fails. Newly-created rows are removed first, while
        // pre-existing wallets are restored through an owner- and snapshot-checked CAS so a
        // concurrent recharge cannot be overwritten by an import failure.
        let created_result = self.rollback_created_users(mutation_journal).await;
        let existing_wallet_result = self.rollback_existing_wallets(mutation_journal).await;
        let existing_users_result = self.rollback_existing_users(mutation_journal).await;
        let existing_groups_result = self.rollback_existing_user_groups(mutation_journal).await;
        let existing_api_keys_result = self.rollback_existing_api_keys(mutation_journal).await;
        let existing_result = combine_rollback_results(
            existing_users_result,
            existing_groups_result,
            "standalone existing users/groups",
        );
        let existing_result = combine_rollback_results(
            existing_api_keys_result,
            existing_result,
            "standalone existing API keys",
        );
        let restore_result = combine_rollback_results(
            created_result,
            existing_wallet_result,
            "standalone users wallets",
        );
        combine_rollback_results(restore_result, existing_result, "standalone users")
    }
}
