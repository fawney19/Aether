use async_trait::async_trait;
use serde_json::Value;

pub use aether_billing_contracts::StoredBillingModelContext;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AdminBillingRuleRecord {
    pub id: String,
    pub name: String,
    pub task_type: String,
    pub global_model_id: Option<String>,
    pub model_id: Option<String>,
    pub expression: String,
    pub variables: Value,
    pub dimension_mappings: Value,
    pub is_enabled: bool,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_secs: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdminBillingRuleWriteInput {
    pub name: String,
    pub task_type: String,
    pub global_model_id: Option<String>,
    pub model_id: Option<String>,
    pub expression: String,
    pub variables: Value,
    pub dimension_mappings: Value,
    pub is_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AdminBillingCollectorRecord {
    pub id: String,
    pub api_format: String,
    pub task_type: String,
    pub dimension_name: String,
    pub source_type: String,
    pub source_path: Option<String>,
    pub value_type: String,
    pub transform_expression: Option<String>,
    pub default_value: Option<String>,
    pub priority: i32,
    pub is_enabled: bool,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_secs: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdminBillingCollectorWriteInput {
    pub api_format: String,
    pub task_type: String,
    pub dimension_name: String,
    pub source_type: String,
    pub source_path: Option<String>,
    pub value_type: String,
    pub transform_expression: Option<String>,
    pub default_value: Option<String>,
    pub priority: i32,
    pub is_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AdminBillingPresetApplyResult {
    pub preset: String,
    pub mode: String,
    pub created: u64,
    pub updated: u64,
    pub skipped: u64,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AdminBillingMutationOutcome<T> {
    Applied(T),
    NotFound,
    Invalid(String),
    Unavailable,
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PaymentGatewayConfigRecord {
    pub provider: String,
    pub enabled: bool,
    pub endpoint_url: String,
    pub callback_base_url: Option<String>,
    pub merchant_id: String,
    pub merchant_key_encrypted: Option<String>,
    pub pay_currency: String,
    pub usd_exchange_rate: f64,
    pub min_recharge_usd: f64,
    pub channels_json: Value,
    pub created_at_unix_secs: u64,
    pub updated_at_unix_secs: u64,
}

impl std::fmt::Debug for PaymentGatewayConfigRecord {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PaymentGatewayConfigRecord")
            .field("provider", &self.provider)
            .field("enabled", &self.enabled)
            .field("endpoint_url", &"[REDACTED]")
            .field(
                "callback_base_url",
                &self.callback_base_url.as_ref().map(|_| "[REDACTED]"),
            )
            .field("merchant_id", &self.merchant_id)
            .field(
                "merchant_key_encrypted",
                &self.merchant_key_encrypted.as_ref().map(|_| "[REDACTED]"),
            )
            .field("channels_json", &"[REDACTED]")
            .field("created_at_unix_secs", &self.created_at_unix_secs)
            .field("updated_at_unix_secs", &self.updated_at_unix_secs)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq)]
pub struct PaymentGatewayConfigWriteInput {
    pub provider: String,
    pub enabled: bool,
    pub endpoint_url: String,
    pub callback_base_url: Option<String>,
    pub merchant_id: String,
    pub merchant_key_encrypted: Option<String>,
    pub preserve_existing_secret: bool,
    pub pay_currency: String,
    pub usd_exchange_rate: f64,
    pub min_recharge_usd: f64,
    pub channels_json: Value,
}

impl std::fmt::Debug for PaymentGatewayConfigWriteInput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PaymentGatewayConfigWriteInput")
            .field("provider", &self.provider)
            .field("enabled", &self.enabled)
            .field("endpoint_url", &"[REDACTED]")
            .field(
                "callback_base_url",
                &self.callback_base_url.as_ref().map(|_| "[REDACTED]"),
            )
            .field("merchant_id", &self.merchant_id)
            .field(
                "merchant_key_encrypted",
                &self.merchant_key_encrypted.as_ref().map(|_| "[REDACTED]"),
            )
            .field("preserve_existing_secret", &self.preserve_existing_secret)
            .field("channels_json", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq)]
pub struct PaymentGatewaySecretCasUpdate {
    pub provider: String,
    pub expected_merchant_key_encrypted: String,
    pub merchant_key_encrypted: String,
}

impl std::fmt::Debug for PaymentGatewaySecretCasUpdate {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PaymentGatewaySecretCasUpdate")
            .field("provider", &self.provider)
            .field("expected_merchant_key_encrypted", &"[REDACTED]")
            .field("merchant_key_encrypted", &"[REDACTED]")
            .finish()
    }
}

#[derive(Clone, PartialEq)]
pub struct PaymentGatewayConfigCasWriteInput {
    pub input: PaymentGatewayConfigWriteInput,
    pub expected_existing: bool,
    pub expected_merchant_key_encrypted: Option<String>,
}

impl std::fmt::Debug for PaymentGatewayConfigCasWriteInput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PaymentGatewayConfigCasWriteInput")
            .field("input", &self.input)
            .field("expected_existing", &self.expected_existing)
            .field(
                "expected_merchant_key_encrypted",
                &self
                    .expected_merchant_key_encrypted
                    .as_ref()
                    .map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

#[cfg(test)]
mod payment_gateway_debug_tests {
    use super::{PaymentGatewayConfigCasWriteInput, PaymentGatewayConfigWriteInput};

    #[test]
    fn payment_gateway_config_debug_output_redacts_credential_material() {
        let input = PaymentGatewayConfigCasWriteInput {
            input: PaymentGatewayConfigWriteInput {
                provider: "stripe".to_string(),
                enabled: true,
                endpoint_url: "https://endpoint.example/?key=endpoint-canary".to_string(),
                callback_base_url: Some(
                    "https://callback.example/?token=callback-canary".to_string(),
                ),
                merchant_id: "merchant".to_string(),
                merchant_key_encrypted: Some("merchant-key-canary".to_string()),
                preserve_existing_secret: false,
                pay_currency: "USD".to_string(),
                usd_exchange_rate: 1.0,
                min_recharge_usd: 1.0,
                channels_json: serde_json::json!({"secret": "channels-canary"}),
            },
            expected_existing: true,
            expected_merchant_key_encrypted: Some("expected-merchant-key-canary".to_string()),
        };

        let debug = format!("{input:?}");
        assert!(debug.contains("[REDACTED]"));
        for secret in [
            "endpoint-canary",
            "callback-canary",
            "merchant-key-canary",
            "channels-canary",
            "expected-merchant-key-canary",
        ] {
            assert!(
                !debug.contains(secret),
                "debug output leaked {secret}: {debug}"
            );
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BillingPlanRecord {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub price_amount: f64,
    pub price_currency: String,
    pub duration_unit: String,
    pub duration_value: i64,
    pub enabled: bool,
    pub sort_order: i64,
    pub max_active_per_user: i64,
    pub purchase_limit_scope: String,
    pub entitlements_json: Value,
    pub created_at_unix_secs: u64,
    pub updated_at_unix_secs: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BillingPlanWriteInput {
    pub title: String,
    pub description: Option<String>,
    pub price_amount: f64,
    pub price_currency: String,
    pub duration_unit: String,
    pub duration_value: i64,
    pub enabled: bool,
    pub sort_order: i64,
    pub max_active_per_user: i64,
    pub purchase_limit_scope: String,
    pub entitlements_json: Value,
}

/// Convert a plan duration into whole days without allowing integer or
/// `chrono::TimeDelta` overflow. Plan snapshots are persisted and may later be
/// fulfilled by any database adapter, so the accepted range must be portable
/// across all of them.
pub fn checked_plan_duration_days(duration_unit: &str, duration_value: i64) -> Result<i64, String> {
    if duration_value <= 0 {
        return Err("plan duration_value must be positive".to_string());
    }
    let days = match duration_unit.trim() {
        "day" | "custom" => Some(duration_value),
        "month" => duration_value.checked_mul(30),
        "year" => duration_value.checked_mul(365),
        _ => return Err("plan duration_unit is invalid".to_string()),
    }
    .ok_or_else(|| "plan duration exceeds the supported range".to_string())?;
    chrono::TimeDelta::try_days(days)
        .ok_or_else(|| "plan duration exceeds the supported range".to_string())?;
    Ok(days)
}

/// Read a persisted plan snapshot using the historical month/one defaults,
/// while rejecting malformed or unrepresentable explicit values.
pub fn checked_plan_duration_days_from_snapshot(snapshot: &Value) -> Result<i64, String> {
    let duration_unit = match snapshot.get("duration_unit") {
        None => "month",
        Some(Value::String(value)) => value.as_str(),
        Some(_) => return Err("product_snapshot.duration_unit is invalid".to_string()),
    };
    let duration_value = match snapshot.get("duration_value") {
        None => 1,
        Some(value) => value
            .as_i64()
            .ok_or_else(|| "product_snapshot.duration_value must be an integer".to_string())?,
    };
    checked_plan_duration_days(duration_unit, duration_value)
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct UserPlanEntitlementRecord {
    pub id: String,
    pub user_id: String,
    pub plan_id: String,
    pub payment_order_id: String,
    pub status: String,
    pub starts_at_unix_secs: u64,
    pub expires_at_unix_secs: u64,
    pub entitlements_snapshot: Value,
    pub created_at_unix_secs: u64,
    pub updated_at_unix_secs: u64,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct UserDailyQuotaAvailabilityRecord {
    pub has_active_daily_quota: bool,
    pub total_quota_usd: f64,
    pub used_usd: f64,
    pub remaining_usd: f64,
    pub allow_wallet_overage: bool,
}

impl UserDailyQuotaAvailabilityRecord {
    pub fn daily_allowance(&self) -> Option<aether_wallet::DailyAllowance> {
        self.has_active_daily_quota
            .then_some(aether_wallet::DailyAllowance {
                remaining_usd: self.remaining_usd,
                allow_wallet_overage: self.allow_wallet_overage,
            })
    }
}

#[async_trait]
pub trait BillingReadRepository: Send + Sync {
    async fn find_model_context(
        &self,
        provider_id: &str,
        provider_api_key_id: Option<&str>,
        global_model_name: &str,
    ) -> Result<Option<StoredBillingModelContext>, crate::DataLayerError>;

    async fn find_model_context_by_model_id(
        &self,
        provider_id: &str,
        provider_api_key_id: Option<&str>,
        model_id: &str,
    ) -> Result<Option<StoredBillingModelContext>, crate::DataLayerError> {
        let _ = (provider_id, provider_api_key_id, model_id);
        Ok(None)
    }

    async fn admin_billing_enabled_default_value_exists(
        &self,
        api_format: &str,
        task_type: &str,
        dimension_name: &str,
        existing_id: Option<&str>,
    ) -> Result<Option<bool>, crate::DataLayerError> {
        let _ = (api_format, task_type, dimension_name, existing_id);
        Ok(None)
    }

    async fn create_admin_billing_rule(
        &self,
        input: &AdminBillingRuleWriteInput,
    ) -> Result<AdminBillingMutationOutcome<AdminBillingRuleRecord>, crate::DataLayerError> {
        let _ = input;
        Ok(AdminBillingMutationOutcome::Unavailable)
    }

    async fn list_admin_billing_rules(
        &self,
        task_type: Option<&str>,
        is_enabled: Option<bool>,
        page: u32,
        page_size: u32,
    ) -> Result<Option<(Vec<AdminBillingRuleRecord>, u64)>, crate::DataLayerError> {
        let _ = (task_type, is_enabled, page, page_size);
        Ok(None)
    }

    async fn find_admin_billing_rule(
        &self,
        rule_id: &str,
    ) -> Result<Option<AdminBillingRuleRecord>, crate::DataLayerError> {
        let _ = rule_id;
        Ok(None)
    }

    async fn update_admin_billing_rule(
        &self,
        rule_id: &str,
        input: &AdminBillingRuleWriteInput,
    ) -> Result<AdminBillingMutationOutcome<AdminBillingRuleRecord>, crate::DataLayerError> {
        let _ = (rule_id, input);
        Ok(AdminBillingMutationOutcome::Unavailable)
    }

    async fn create_admin_billing_collector(
        &self,
        input: &AdminBillingCollectorWriteInput,
    ) -> Result<AdminBillingMutationOutcome<AdminBillingCollectorRecord>, crate::DataLayerError>
    {
        let _ = input;
        Ok(AdminBillingMutationOutcome::Unavailable)
    }

    async fn list_admin_billing_collectors(
        &self,
        api_format: Option<&str>,
        task_type: Option<&str>,
        dimension_name: Option<&str>,
        is_enabled: Option<bool>,
        page: u32,
        page_size: u32,
    ) -> Result<Option<(Vec<AdminBillingCollectorRecord>, u64)>, crate::DataLayerError> {
        let _ = (
            api_format,
            task_type,
            dimension_name,
            is_enabled,
            page,
            page_size,
        );
        Ok(None)
    }

    async fn find_admin_billing_collector(
        &self,
        collector_id: &str,
    ) -> Result<Option<AdminBillingCollectorRecord>, crate::DataLayerError> {
        let _ = collector_id;
        Ok(None)
    }

    async fn update_admin_billing_collector(
        &self,
        collector_id: &str,
        input: &AdminBillingCollectorWriteInput,
    ) -> Result<AdminBillingMutationOutcome<AdminBillingCollectorRecord>, crate::DataLayerError>
    {
        let _ = (collector_id, input);
        Ok(AdminBillingMutationOutcome::Unavailable)
    }

    async fn apply_admin_billing_preset(
        &self,
        preset: &str,
        mode: &str,
        collectors: &[AdminBillingCollectorWriteInput],
    ) -> Result<AdminBillingMutationOutcome<AdminBillingPresetApplyResult>, crate::DataLayerError>
    {
        let _ = (preset, mode, collectors);
        Ok(AdminBillingMutationOutcome::Unavailable)
    }

    async fn find_payment_gateway_config(
        &self,
        provider: &str,
    ) -> Result<Option<PaymentGatewayConfigRecord>, crate::DataLayerError> {
        let _ = provider;
        Ok(None)
    }

    /// Re-read a gateway configuration from the authoritative backing store.
    /// Implementations without a read cache may delegate to the normal read.
    async fn find_payment_gateway_config_strong(
        &self,
        provider: &str,
    ) -> Result<Option<PaymentGatewayConfigRecord>, crate::DataLayerError> {
        self.find_payment_gateway_config(provider).await
    }

    /// Replace only the encrypted merchant secret when the exact previously
    /// observed ciphertext is still stored. Timestamps and all other fields
    /// must remain unchanged.
    async fn compare_and_swap_payment_gateway_secret(
        &self,
        update: &PaymentGatewaySecretCasUpdate,
    ) -> Result<bool, crate::DataLayerError> {
        let _ = update;
        Ok(false)
    }

    /// Create a configuration only when absent, or update it only when the
    /// exact nullable merchant-secret fence still matches.
    async fn compare_and_swap_payment_gateway_config(
        &self,
        input: &PaymentGatewayConfigCasWriteInput,
    ) -> Result<AdminBillingMutationOutcome<PaymentGatewayConfigRecord>, crate::DataLayerError>
    {
        let _ = input;
        Ok(AdminBillingMutationOutcome::Unavailable)
    }

    async fn upsert_payment_gateway_config(
        &self,
        input: &PaymentGatewayConfigWriteInput,
    ) -> Result<AdminBillingMutationOutcome<PaymentGatewayConfigRecord>, crate::DataLayerError>
    {
        let _ = input;
        Ok(AdminBillingMutationOutcome::Unavailable)
    }

    async fn list_provider_expenses(
        &self,
        query: &super::ProviderExpenseQuery,
    ) -> Result<Option<super::ProviderExpensePage>, crate::DataLayerError> {
        let _ = query;
        Ok(None)
    }
    async fn create_provider_expense(
        &self,
        input: &super::ProviderExpenseInput,
    ) -> Result<AdminBillingMutationOutcome<super::ProviderExpenseRecord>, crate::DataLayerError>
    {
        let _ = input;
        Ok(AdminBillingMutationOutcome::Unavailable)
    }
    async fn void_provider_expense(
        &self,
        id: &str,
        operator: Option<&str>,
    ) -> Result<AdminBillingMutationOutcome<super::ProviderExpenseRecord>, crate::DataLayerError>
    {
        let _ = (id, operator);
        Ok(AdminBillingMutationOutcome::Unavailable)
    }

    async fn list_billing_plans(
        &self,
        include_disabled: bool,
    ) -> Result<Option<Vec<BillingPlanRecord>>, crate::DataLayerError> {
        let _ = include_disabled;
        Ok(None)
    }

    async fn find_billing_plan(
        &self,
        plan_id: &str,
    ) -> Result<Option<BillingPlanRecord>, crate::DataLayerError> {
        let _ = plan_id;
        Ok(None)
    }

    async fn create_billing_plan(
        &self,
        input: &BillingPlanWriteInput,
    ) -> Result<AdminBillingMutationOutcome<BillingPlanRecord>, crate::DataLayerError> {
        let _ = input;
        Ok(AdminBillingMutationOutcome::Unavailable)
    }

    async fn update_billing_plan(
        &self,
        plan_id: &str,
        input: &BillingPlanWriteInput,
    ) -> Result<AdminBillingMutationOutcome<BillingPlanRecord>, crate::DataLayerError> {
        let _ = (plan_id, input);
        Ok(AdminBillingMutationOutcome::Unavailable)
    }

    async fn set_billing_plan_enabled(
        &self,
        plan_id: &str,
        enabled: bool,
    ) -> Result<AdminBillingMutationOutcome<BillingPlanRecord>, crate::DataLayerError> {
        let _ = (plan_id, enabled);
        Ok(AdminBillingMutationOutcome::Unavailable)
    }

    async fn delete_billing_plan(
        &self,
        plan_id: &str,
    ) -> Result<AdminBillingMutationOutcome<()>, crate::DataLayerError> {
        let _ = plan_id;
        Ok(AdminBillingMutationOutcome::Unavailable)
    }

    async fn list_user_plan_entitlements(
        &self,
        user_id: &str,
    ) -> Result<Option<Vec<UserPlanEntitlementRecord>>, crate::DataLayerError> {
        let _ = user_id;
        Ok(None)
    }

    async fn list_user_plan_entitlements_with_history(
        &self,
        user_id: &str,
        include_inactive: bool,
    ) -> Result<Option<Vec<UserPlanEntitlementRecord>>, crate::DataLayerError> {
        if include_inactive {
            Ok(None)
        } else {
            self.list_user_plan_entitlements(user_id).await
        }
    }

    async fn revoke_user_plan_entitlement(
        &self,
        user_id: &str,
        entitlement_id: &str,
    ) -> Result<AdminBillingMutationOutcome<()>, crate::DataLayerError> {
        let _ = (user_id, entitlement_id);
        Ok(AdminBillingMutationOutcome::Unavailable)
    }

    /// True when the quota result already contains the stored user opt-in,
    /// even for an account with no active grants.
    fn daily_quota_includes_user_preferences(&self) -> bool {
        false
    }

    async fn find_user_daily_quota_availability(
        &self,
        user_id: &str,
    ) -> Result<Option<UserDailyQuotaAvailabilityRecord>, crate::DataLayerError> {
        let _ = user_id;
        Ok(None)
    }
}
