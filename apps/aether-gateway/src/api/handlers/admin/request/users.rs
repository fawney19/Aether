use super::AdminAppState;
use crate::GatewayError;

impl<'a> AdminAppState<'a> {
    pub(crate) async fn find_user_auth_by_id(
        &self,
        user_id: &str,
    ) -> Result<Option<aether_data_runtime::repository::users::StoredUserAuthRecord>, GatewayError>
    {
        self.app.find_user_auth_by_id(user_id).await
    }

    pub(crate) async fn list_users_by_ids(
        &self,
        user_ids: &[String],
    ) -> Result<Vec<aether_data_runtime::repository::users::StoredUserSummary>, GatewayError> {
        self.app.list_users_by_ids(user_ids).await
    }

    pub(crate) async fn resolve_auth_user_summaries_by_ids(
        &self,
        user_ids: &[String],
    ) -> Result<
        std::collections::BTreeMap<
            String,
            aether_data_runtime::repository::users::StoredUserSummary,
        >,
        GatewayError,
    > {
        self.app.resolve_auth_user_summaries_by_ids(user_ids).await
    }

    pub(crate) async fn search_auth_user_summaries_by_username(
        &self,
        username_search: &str,
    ) -> Result<Vec<aether_data_runtime::repository::users::StoredUserSummary>, GatewayError> {
        self.app
            .search_auth_user_summaries_by_username(username_search)
            .await
    }

    pub(crate) async fn list_export_users_page(
        &self,
        query: &aether_data_runtime::repository::users::UserExportListQuery,
    ) -> Result<Vec<aether_data_runtime::repository::users::StoredUserExportRow>, GatewayError>
    {
        self.app.list_export_users_page(query).await
    }

    pub(crate) async fn count_export_users(
        &self,
        query: &aether_data_runtime::repository::users::UserExportListQuery,
    ) -> Result<u64, GatewayError> {
        self.app.count_export_users(query).await
    }

    pub(crate) async fn find_export_user_by_id(
        &self,
        user_id: &str,
    ) -> Result<Option<aether_data_runtime::repository::users::StoredUserExportRow>, GatewayError>
    {
        self.app.find_export_user_by_id(user_id).await
    }

    pub(crate) async fn list_user_auth_by_ids(
        &self,
        user_ids: &[String],
    ) -> Result<Vec<aether_data_runtime::repository::users::StoredUserAuthRecord>, GatewayError>
    {
        self.app.list_user_auth_by_ids(user_ids).await
    }

    pub(crate) async fn find_user_auth_by_identifier(
        &self,
        identifier: &str,
    ) -> Result<Option<aether_data_runtime::repository::users::StoredUserAuthRecord>, GatewayError>
    {
        self.app.find_user_auth_by_identifier(identifier).await
    }

    pub(crate) async fn list_user_groups(
        &self,
    ) -> Result<Vec<aether_data_runtime::repository::users::StoredUserGroup>, GatewayError> {
        self.app.list_user_groups().await
    }

    pub(crate) async fn find_user_group_by_id(
        &self,
        group_id: &str,
    ) -> Result<Option<aether_data_runtime::repository::users::StoredUserGroup>, GatewayError> {
        self.app.find_user_group_by_id(group_id).await
    }

    pub(crate) async fn list_user_groups_by_ids(
        &self,
        group_ids: &[String],
    ) -> Result<Vec<aether_data_runtime::repository::users::StoredUserGroup>, GatewayError> {
        self.app.list_user_groups_by_ids(group_ids).await
    }

    pub(crate) async fn create_user_group(
        &self,
        record: aether_data_runtime::repository::users::UpsertUserGroupRecord,
    ) -> Result<Option<aether_data_runtime::repository::users::StoredUserGroup>, GatewayError> {
        self.app.create_user_group(record).await
    }

    pub(crate) async fn update_user_group(
        &self,
        group_id: &str,
        record: aether_data_runtime::repository::users::UpsertUserGroupRecord,
    ) -> Result<Option<aether_data_runtime::repository::users::StoredUserGroup>, GatewayError> {
        self.app.update_user_group(group_id, record).await
    }

    pub(crate) async fn restore_user_group_if_matches(
        &self,
        expected: &aether_data_runtime::repository::users::StoredUserGroup,
        restored: &aether_data_runtime::repository::users::StoredUserGroup,
    ) -> Result<bool, GatewayError> {
        self.app
            .restore_user_group_if_matches(expected, restored)
            .await
    }

    pub(crate) async fn delete_user_group(&self, group_id: &str) -> Result<bool, GatewayError> {
        self.app.delete_user_group(group_id).await
    }

    pub(crate) async fn list_user_group_members(
        &self,
        group_id: &str,
    ) -> Result<Vec<aether_data_runtime::repository::users::StoredUserGroupMember>, GatewayError>
    {
        self.app.list_user_group_members(group_id).await
    }

    pub(crate) async fn resolve_usage_user_group_member_ids(
        &self,
        group_id: &str,
        include_inactive: bool,
        exclude_admin: bool,
    ) -> Result<Option<Vec<String>>, GatewayError> {
        if self.find_user_group_by_id(group_id).await?.is_none() {
            return Ok(None);
        }

        let mut user_ids = self
            .list_user_group_members(group_id)
            .await?
            .into_iter()
            .filter(|member| !member.is_deleted)
            .filter(|member| include_inactive || member.is_active)
            .filter(|member| !exclude_admin || !member.role.eq_ignore_ascii_case("admin"))
            .map(|member| member.user_id)
            .collect::<Vec<_>>();
        user_ids.sort();
        user_ids.dedup();
        Ok(Some(user_ids))
    }

    pub(crate) async fn replace_user_group_members(
        &self,
        group_id: &str,
        user_ids: &[String],
    ) -> Result<Vec<aether_data_runtime::repository::users::StoredUserGroupMember>, GatewayError>
    {
        self.app
            .replace_user_group_members(group_id, user_ids)
            .await
    }

    pub(crate) async fn list_user_groups_for_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<aether_data_runtime::repository::users::StoredUserGroup>, GatewayError> {
        self.app.list_user_groups_for_user(user_id).await
    }

    pub(crate) async fn list_user_group_memberships_by_user_ids(
        &self,
        user_ids: &[String],
    ) -> Result<Vec<aether_data_runtime::repository::users::StoredUserGroupMembership>, GatewayError>
    {
        self.app
            .list_user_group_memberships_by_user_ids(user_ids)
            .await
    }

    pub(crate) async fn replace_user_groups_for_user(
        &self,
        user_id: &str,
        group_ids: &[String],
    ) -> Result<Vec<aether_data_runtime::repository::users::StoredUserGroup>, GatewayError> {
        self.app
            .replace_user_groups_for_user(user_id, group_ids)
            .await
    }

    pub(crate) async fn restore_user_groups_if_matches(
        &self,
        user_id: &str,
        expected_group_ids: &[String],
        restored_group_ids: &[String],
    ) -> Result<bool, GatewayError> {
        self.app
            .restore_user_groups_if_matches(user_id, expected_group_ids, restored_group_ids)
            .await
    }

    pub(crate) async fn include_default_user_group_ids(
        &self,
        group_ids: &[String],
    ) -> Result<Vec<String>, GatewayError> {
        self.app.include_default_user_group_ids(group_ids).await
    }

    pub(crate) async fn include_default_user_group_ids_for_role(
        &self,
        group_ids: &[String],
        role: &str,
    ) -> Result<Vec<String>, GatewayError> {
        self.app
            .include_default_user_group_ids_for_role(group_ids, role)
            .await
    }

    pub(crate) async fn effective_default_user_group_id(
        &self,
    ) -> Result<Option<String>, GatewayError> {
        self.app.effective_default_user_group_id().await
    }

    pub(crate) async fn add_user_to_group(
        &self,
        group_id: &str,
        user_id: &str,
    ) -> Result<bool, GatewayError> {
        self.app.add_user_to_group(group_id, user_id).await
    }

    pub(crate) async fn add_all_users_to_group(&self, group_id: &str) -> Result<(), GatewayError> {
        self.app.add_all_users_to_group(group_id).await
    }

    pub(crate) async fn is_other_user_auth_email_taken(
        &self,
        email: &str,
        user_id: &str,
    ) -> Result<bool, GatewayError> {
        self.app
            .is_other_user_auth_email_taken(email, user_id)
            .await
    }

    pub(crate) async fn is_other_user_auth_username_taken(
        &self,
        username: &str,
        user_id: &str,
    ) -> Result<bool, GatewayError> {
        self.app
            .is_other_user_auth_username_taken(username, user_id)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn create_local_auth_user_with_settings(
        &self,
        email: Option<String>,
        email_verified: bool,
        username: String,
        password_hash: String,
        role: String,
        allowed_providers: Option<Vec<String>>,
        allowed_api_formats: Option<Vec<String>>,
        allowed_models: Option<Vec<String>>,
        rate_limit: Option<i32>,
    ) -> Result<Option<aether_data_runtime::repository::users::StoredUserAuthRecord>, GatewayError>
    {
        self.app
            .create_local_auth_user_with_settings(
                email,
                email_verified,
                username,
                password_hash,
                role,
                allowed_providers,
                allowed_api_formats,
                allowed_models,
                rate_limit,
            )
            .await
    }

    pub(crate) async fn initialize_auth_user_wallet(
        &self,
        user_id: &str,
        initial_gift_usd: f64,
        unlimited: bool,
    ) -> Result<Option<aether_data_runtime::repository::wallet::StoredWalletSnapshot>, GatewayError>
    {
        self.app
            .initialize_auth_user_wallet(user_id, initial_gift_usd, unlimited)
            .await
    }

    pub(crate) async fn initialize_auth_user_wallet_with_outcome(
        &self,
        user_id: &str,
        initial_gift_usd: f64,
        unlimited: bool,
    ) -> Result<
        Option<aether_data_runtime::repository::wallet::InitializeAuthWalletOutcome>,
        GatewayError,
    > {
        self.app
            .initialize_auth_user_wallet_with_outcome(user_id, initial_gift_usd, unlimited)
            .await
    }

    pub(crate) async fn initialize_auth_api_key_wallet(
        &self,
        api_key_id: &str,
        initial_gift_usd: f64,
        unlimited: bool,
    ) -> Result<Option<aether_data_runtime::repository::wallet::StoredWalletSnapshot>, GatewayError>
    {
        self.app
            .initialize_auth_api_key_wallet(api_key_id, initial_gift_usd, unlimited)
            .await
    }

    pub(crate) async fn initialize_auth_api_key_wallet_with_outcome(
        &self,
        api_key_id: &str,
        initial_gift_usd: f64,
        unlimited: bool,
    ) -> Result<
        Option<aether_data_runtime::repository::wallet::InitializeAuthWalletOutcome>,
        GatewayError,
    > {
        self.app
            .initialize_auth_api_key_wallet_with_outcome(api_key_id, initial_gift_usd, unlimited)
            .await
    }

    pub(crate) async fn delete_wallet_if_unreferenced(
        &self,
        wallet_id: &str,
        owner: aether_data_runtime::repository::wallet::WalletLookupKey<'_>,
    ) -> Result<bool, GatewayError> {
        self.app
            .delete_wallet_if_unreferenced(wallet_id, owner)
            .await
    }

    pub(crate) async fn delete_wallet_if_snapshot_matches_and_unreferenced(
        &self,
        expected: &aether_data_runtime::repository::wallet::StoredWalletSnapshot,
        owner: aether_data_runtime::repository::wallet::WalletLookupKey<'_>,
    ) -> Result<bool, GatewayError> {
        self.app
            .delete_wallet_if_snapshot_matches_and_unreferenced(expected, owner)
            .await
    }

    pub(crate) async fn restore_wallet_if_snapshot_matches(
        &self,
        before: &aether_data_runtime::repository::wallet::StoredWalletSnapshot,
        after: &aether_data_runtime::repository::wallet::StoredWalletSnapshot,
        owner: aether_data_runtime::repository::wallet::WalletLookupKey<'_>,
    ) -> Result<bool, GatewayError> {
        self.app
            .restore_wallet_if_snapshot_matches(before, after, owner)
            .await
    }

    pub(crate) async fn update_local_auth_user_profile(
        &self,
        user_id: &str,
        email_present: bool,
        email: Option<String>,
        email_verified: Option<bool>,
        username: Option<String>,
    ) -> Result<Option<aether_data_runtime::repository::users::StoredUserAuthRecord>, GatewayError>
    {
        self.app
            .update_local_auth_user_profile(user_id, email_present, email, email_verified, username)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn restore_local_auth_user_state_if_matches(
        &self,
        expected_auth: &aether_data_runtime::repository::users::StoredUserAuthRecord,
        restored_auth: &aether_data_runtime::repository::users::StoredUserAuthRecord,
        expected_export: &aether_data_runtime::repository::users::StoredUserExportRow,
        restored_export: &aether_data_runtime::repository::users::StoredUserExportRow,
        expected_model_capability_settings: Option<&serde_json::Value>,
        restored_model_capability_settings: Option<serde_json::Value>,
        expected_feature_settings: Option<&serde_json::Value>,
        restored_feature_settings: Option<serde_json::Value>,
    ) -> Result<bool, GatewayError> {
        self.app
            .restore_local_auth_user_state_if_matches(
                expected_auth,
                restored_auth,
                expected_export,
                restored_export,
                expected_model_capability_settings,
                restored_model_capability_settings,
                expected_feature_settings,
                restored_feature_settings,
            )
            .await
    }

    pub(crate) async fn update_local_auth_user_password_hash(
        &self,
        user_id: &str,
        password_hash: String,
        updated_at: chrono::DateTime<chrono::Utc>,
    ) -> Result<Option<aether_data_runtime::repository::users::StoredUserAuthRecord>, GatewayError>
    {
        self.app
            .update_local_auth_user_password_hash(user_id, password_hash, updated_at)
            .await
    }

    pub(crate) async fn restore_local_auth_user_password_hash_if_matches(
        &self,
        user_id: &str,
        expected_password_hash: Option<&str>,
        password_hash: Option<String>,
        updated_at: chrono::DateTime<chrono::Utc>,
    ) -> Result<bool, GatewayError> {
        self.app
            .restore_local_auth_user_password_hash_if_matches(
                user_id,
                expected_password_hash,
                password_hash,
                updated_at,
            )
            .await
    }

    pub(crate) async fn reset_local_auth_user_password_and_revoke_sessions(
        &self,
        user_id: &str,
        password_hash: String,
        changed_at: chrono::DateTime<chrono::Utc>,
    ) -> Result<bool, GatewayError> {
        self.app
            .reset_local_auth_user_password_and_revoke_sessions(user_id, password_hash, changed_at)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn update_local_auth_user_admin_fields(
        &self,
        user_id: &str,
        role: Option<String>,
        allowed_providers_present: bool,
        allowed_providers: Option<Vec<String>>,
        allowed_api_formats_present: bool,
        allowed_api_formats: Option<Vec<String>>,
        allowed_models_present: bool,
        allowed_models: Option<Vec<String>>,
        rate_limit_present: bool,
        rate_limit: Option<i32>,
        is_active: Option<bool>,
    ) -> Result<Option<aether_data_runtime::repository::users::StoredUserAuthRecord>, GatewayError>
    {
        self.app
            .update_local_auth_user_admin_fields(
                user_id,
                role,
                allowed_providers_present,
                allowed_providers,
                allowed_api_formats_present,
                allowed_api_formats,
                allowed_models_present,
                allowed_models,
                rate_limit_present,
                rate_limit,
                is_active,
            )
            .await
    }

    pub(crate) async fn update_local_auth_user_policy_modes(
        &self,
        user_id: &str,
        allowed_providers_mode: Option<String>,
        allowed_api_formats_mode: Option<String>,
        allowed_models_mode: Option<String>,
        rate_limit_mode: Option<String>,
    ) -> Result<Option<aether_data_runtime::repository::users::StoredUserAuthRecord>, GatewayError>
    {
        self.app
            .update_local_auth_user_policy_modes(
                user_id,
                allowed_providers_mode,
                allowed_api_formats_mode,
                allowed_models_mode,
                rate_limit_mode,
            )
            .await
    }

    pub(crate) async fn update_auth_user_wallet_limit_mode(
        &self,
        user_id: &str,
        limit_mode: &str,
    ) -> Result<Option<aether_data_runtime::repository::wallet::StoredWalletSnapshot>, GatewayError>
    {
        self.app
            .update_auth_user_wallet_limit_mode(user_id, limit_mode)
            .await
    }

    pub(crate) async fn update_auth_api_key_wallet_limit_mode(
        &self,
        api_key_id: &str,
        limit_mode: &str,
    ) -> Result<Option<aether_data_runtime::repository::wallet::StoredWalletSnapshot>, GatewayError>
    {
        self.app
            .update_auth_api_key_wallet_limit_mode(api_key_id, limit_mode)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn update_auth_user_wallet_snapshot(
        &self,
        user_id: &str,
        balance: f64,
        gift_balance: f64,
        limit_mode: &str,
        currency: &str,
        status: &str,
        total_recharged: f64,
        total_consumed: f64,
        total_refunded: f64,
        total_adjusted: f64,
        updated_at_unix_secs: Option<u64>,
    ) -> Result<Option<aether_data_runtime::repository::wallet::StoredWalletSnapshot>, GatewayError>
    {
        self.app
            .update_auth_user_wallet_snapshot(
                user_id,
                balance,
                gift_balance,
                limit_mode,
                currency,
                status,
                total_recharged,
                total_consumed,
                total_refunded,
                total_adjusted,
                updated_at_unix_secs,
            )
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn update_auth_api_key_wallet_snapshot(
        &self,
        api_key_id: &str,
        balance: f64,
        gift_balance: f64,
        limit_mode: &str,
        currency: &str,
        status: &str,
        total_recharged: f64,
        total_consumed: f64,
        total_refunded: f64,
        total_adjusted: f64,
        updated_at_unix_secs: Option<u64>,
    ) -> Result<Option<aether_data_runtime::repository::wallet::StoredWalletSnapshot>, GatewayError>
    {
        self.app
            .update_auth_api_key_wallet_snapshot(
                api_key_id,
                balance,
                gift_balance,
                limit_mode,
                currency,
                status,
                total_recharged,
                total_consumed,
                total_refunded,
                total_adjusted,
                updated_at_unix_secs,
            )
            .await
    }

    pub(crate) async fn count_active_admin_users(&self) -> Result<u64, GatewayError> {
        self.app.count_active_admin_users().await
    }

    pub(crate) async fn update_user_model_capability_settings(
        &self,
        user_id: &str,
        settings: Option<serde_json::Value>,
    ) -> Result<Option<serde_json::Value>, GatewayError> {
        self.app
            .update_user_model_capability_settings(user_id, settings)
            .await
    }

    pub(crate) async fn update_user_feature_settings(
        &self,
        user_id: &str,
        settings: Option<serde_json::Value>,
    ) -> Result<Option<serde_json::Value>, GatewayError> {
        self.app
            .update_user_feature_settings(user_id, settings)
            .await
    }

    pub(crate) async fn count_user_pending_refunds(
        &self,
        user_id: &str,
    ) -> Result<u64, GatewayError> {
        self.app.count_user_pending_refunds(user_id).await
    }

    pub(crate) async fn count_user_pending_payment_orders(
        &self,
        user_id: &str,
    ) -> Result<u64, GatewayError> {
        self.app.count_user_pending_payment_orders(user_id).await
    }

    pub(crate) async fn delete_local_auth_user(&self, user_id: &str) -> Result<bool, GatewayError> {
        self.app.delete_local_auth_user(user_id).await
    }

    pub(crate) async fn rollback_provisional_auth_user_with_wallet(
        &self,
        user_id: &str,
        wallet_id: Option<&str>,
    ) -> Result<(), GatewayError> {
        self.app
            .rollback_provisional_auth_user_with_wallet(user_id, wallet_id)
            .await
    }

    pub(crate) async fn list_user_sessions(
        &self,
        user_id: &str,
    ) -> Result<Vec<crate::GatewayUserSessionView>, GatewayError> {
        self.app.list_user_sessions(user_id).await
    }

    pub(crate) async fn find_user_session(
        &self,
        user_id: &str,
        session_id: &str,
    ) -> Result<Option<crate::GatewayUserSessionView>, GatewayError> {
        self.app.find_user_session(user_id, session_id).await
    }

    pub(crate) async fn revoke_user_session(
        &self,
        user_id: &str,
        session_id: &str,
        revoked_at: chrono::DateTime<chrono::Utc>,
        reason: &str,
    ) -> Result<bool, GatewayError> {
        self.app
            .revoke_user_session(user_id, session_id, revoked_at, reason)
            .await
    }

    pub(crate) async fn revoke_all_user_sessions(
        &self,
        user_id: &str,
        revoked_at: chrono::DateTime<chrono::Utc>,
        reason: &str,
    ) -> Result<u64, GatewayError> {
        self.app
            .revoke_all_user_sessions(user_id, revoked_at, reason)
            .await
    }

    pub(crate) async fn list_auth_api_key_snapshots_by_ids(
        &self,
        api_key_ids: &[String],
    ) -> Result<Vec<aether_data_runtime::repository::auth::StoredAuthApiKeySnapshot>, GatewayError>
    {
        self.app
            .data
            .list_auth_api_key_snapshots_by_ids(api_key_ids)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn resolve_auth_api_key_snapshots_by_ids(
        &self,
        api_key_ids: &[String],
    ) -> Result<Vec<aether_data_runtime::repository::auth::StoredAuthApiKeySnapshot>, GatewayError>
    {
        self.app
            .resolve_auth_api_key_snapshots_by_ids(api_key_ids)
            .await
    }

    pub(crate) async fn resolve_auth_api_key_names_by_ids(
        &self,
        api_key_ids: &[String],
    ) -> Result<std::collections::BTreeMap<String, String>, GatewayError> {
        self.app
            .resolve_auth_api_key_names_by_ids(api_key_ids)
            .await
    }

    pub(crate) async fn list_auth_api_key_export_records_by_user_ids(
        &self,
        user_ids: &[String],
    ) -> Result<
        Vec<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app
            .data
            .list_auth_api_key_export_records_by_user_ids(user_ids)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn list_auth_api_key_export_records_by_ids(
        &self,
        api_key_ids: &[String],
    ) -> Result<
        Vec<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app
            .data
            .list_auth_api_key_export_records_by_ids(api_key_ids)
            .await
            .map_err(|err| GatewayError::Internal(err.to_string()))
    }

    pub(crate) async fn list_auth_api_key_export_records_by_name_search(
        &self,
        name_search: &str,
    ) -> Result<
        Vec<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app
            .list_auth_api_key_export_records_by_name_search(name_search)
            .await
    }

    pub(crate) async fn list_auth_api_key_export_standalone_records_page(
        &self,
        query: &aether_data_runtime::repository::auth::StandaloneApiKeyExportListQuery,
    ) -> Result<
        Vec<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app
            .list_auth_api_key_export_standalone_records_page(query)
            .await
    }

    pub(crate) async fn count_auth_api_key_export_standalone_records(
        &self,
        is_active: Option<bool>,
    ) -> Result<u64, GatewayError> {
        self.app
            .count_auth_api_key_export_standalone_records(is_active)
            .await
    }

    pub(crate) async fn list_auth_api_key_export_standalone_records(
        &self,
    ) -> Result<
        Vec<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app.list_auth_api_key_export_standalone_records().await
    }

    pub(crate) async fn find_auth_api_key_export_standalone_record_by_id(
        &self,
        api_key_id: &str,
    ) -> Result<
        Option<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app
            .find_auth_api_key_export_standalone_record_by_id(api_key_id)
            .await
    }

    pub(crate) async fn create_user_api_key(
        &self,
        record: aether_data_runtime::repository::auth::CreateUserApiKeyRecord,
    ) -> Result<
        Option<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app.create_user_api_key(record).await
    }

    pub(crate) async fn create_standalone_api_key(
        &self,
        record: aether_data_runtime::repository::auth::CreateStandaloneApiKeyRecord,
    ) -> Result<
        Option<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app.create_standalone_api_key(record).await
    }

    pub(crate) async fn update_user_api_key_basic(
        &self,
        record: aether_data_runtime::repository::auth::UpdateUserApiKeyBasicRecord,
    ) -> Result<
        Option<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app.update_user_api_key_basic(record).await
    }

    pub(crate) async fn update_standalone_api_key_basic(
        &self,
        record: aether_data_runtime::repository::auth::UpdateStandaloneApiKeyBasicRecord,
    ) -> Result<
        Option<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app.update_standalone_api_key_basic(record).await
    }

    pub(crate) async fn restore_api_key_if_matches(
        &self,
        expected: &aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord,
        restored: &aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord,
    ) -> Result<bool, GatewayError> {
        self.app
            .restore_api_key_if_matches(expected, restored)
            .await
    }

    pub(crate) async fn set_standalone_api_key_active(
        &self,
        api_key_id: &str,
        is_active: bool,
    ) -> Result<
        Option<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app
            .set_standalone_api_key_active(api_key_id, is_active)
            .await
    }

    pub(crate) async fn set_standalone_api_key_feature_settings(
        &self,
        api_key_id: &str,
        feature_settings: Option<serde_json::Value>,
    ) -> Result<
        Option<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app
            .set_standalone_api_key_feature_settings(api_key_id, feature_settings)
            .await
    }

    pub(crate) async fn set_user_api_key_active(
        &self,
        user_id: &str,
        api_key_id: &str,
        is_active: bool,
    ) -> Result<
        Option<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app
            .set_user_api_key_active(user_id, api_key_id, is_active)
            .await
    }

    pub(crate) async fn set_user_api_key_locked(
        &self,
        user_id: &str,
        api_key_id: &str,
        is_locked: bool,
    ) -> Result<bool, GatewayError> {
        self.app
            .set_user_api_key_locked(user_id, api_key_id, is_locked)
            .await
    }

    pub(crate) async fn set_user_api_key_allowed_providers(
        &self,
        user_id: &str,
        api_key_id: &str,
        allowed_providers: Option<Vec<String>>,
    ) -> Result<
        Option<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app
            .set_user_api_key_allowed_providers(user_id, api_key_id, allowed_providers)
            .await
    }

    pub(crate) async fn set_user_api_key_force_capabilities(
        &self,
        user_id: &str,
        api_key_id: &str,
        force_capabilities: Option<serde_json::Value>,
    ) -> Result<
        Option<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app
            .set_user_api_key_force_capabilities(user_id, api_key_id, force_capabilities)
            .await
    }

    pub(crate) async fn set_user_api_key_feature_settings(
        &self,
        user_id: &str,
        api_key_id: &str,
        feature_settings: Option<serde_json::Value>,
    ) -> Result<
        Option<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app
            .set_user_api_key_feature_settings(user_id, api_key_id, feature_settings)
            .await
    }

    pub(crate) async fn set_api_key_usage_totals(
        &self,
        api_key_id: &str,
        total_requests: u64,
        total_tokens: u64,
        total_cost_usd: f64,
    ) -> Result<
        Option<aether_data_runtime::repository::auth::StoredAuthApiKeyExportRecord>,
        GatewayError,
    > {
        self.app
            .set_api_key_usage_totals(api_key_id, total_requests, total_tokens, total_cost_usd)
            .await
    }

    pub(crate) async fn delete_user_api_key(
        &self,
        user_id: &str,
        api_key_id: &str,
    ) -> Result<bool, GatewayError> {
        self.app.delete_user_api_key(user_id, api_key_id).await
    }

    pub(crate) async fn delete_standalone_api_key(
        &self,
        api_key_id: &str,
    ) -> Result<bool, GatewayError> {
        self.app.delete_standalone_api_key(api_key_id).await
    }

    pub(crate) async fn list_wallet_snapshots_by_api_key_ids(
        &self,
        api_key_ids: &[String],
    ) -> Result<Vec<aether_data_runtime::repository::wallet::StoredWalletSnapshot>, GatewayError>
    {
        self.app
            .list_wallet_snapshots_by_api_key_ids(api_key_ids)
            .await
    }

    pub(crate) async fn list_wallet_snapshots_by_user_ids(
        &self,
        user_ids: &[String],
    ) -> Result<Vec<aether_data_runtime::repository::wallet::StoredWalletSnapshot>, GatewayError>
    {
        self.app.list_wallet_snapshots_by_user_ids(user_ids).await
    }

    pub(crate) async fn summarize_usage_total_tokens_by_api_key_ids(
        &self,
        api_key_ids: &[String],
    ) -> Result<std::collections::BTreeMap<String, u64>, GatewayError> {
        self.app
            .summarize_usage_total_tokens_by_api_key_ids(api_key_ids)
            .await
    }

    pub(crate) async fn summarize_usage_totals_by_user_ids(
        &self,
        user_ids: &[String],
    ) -> Result<Vec<aether_data_contracts::repository::usage::StoredUsageUserTotals>, GatewayError>
    {
        self.app.summarize_usage_totals_by_user_ids(user_ids).await
    }

    pub(crate) async fn list_non_admin_export_users(
        &self,
    ) -> Result<Vec<aether_data_runtime::repository::users::StoredUserExportRow>, GatewayError>
    {
        self.app.list_non_admin_export_users().await
    }

    pub(crate) async fn list_export_users(
        &self,
    ) -> Result<Vec<aether_data_runtime::repository::users::StoredUserExportRow>, GatewayError>
    {
        self.app.list_export_users().await
    }
}
