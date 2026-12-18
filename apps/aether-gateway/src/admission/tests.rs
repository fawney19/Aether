use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use aether_contracts::{ExecutionPlan, RequestBody};
use aether_data_contracts::repository::billing::{
    BillingReadRepository, StoredBillingModelContext, UserDailyQuotaAvailabilityRecord,
};
use aether_data_contracts::DataLayerError;
use aether_data_runtime::repository::candidate_selection::InMemoryMinimalCandidateSelectionReadRepository;
use aether_data_runtime::repository::wallet::StoredWalletSnapshot;
use aether_runtime_base::ConcurrencyGate;
use async_trait::async_trait;
use serde_json::json;

use super::{
    capacity::{available_balance_capacity_usd, execution_plan_balance_capacity_rejection},
    pricing::{estimate_execution_plan_cost_upper_bound_usd, PricingLookup},
};
use crate::data::GatewayDataState;
use crate::identity::GatewayLocalAuthRejection;
use crate::tests::support::ai_request::{decision_with_allowed_models, sample_row};
use crate::AppState;

fn state_with_quota_and_wallet(
    quota: UserDailyQuotaAvailabilityRecord,
    context: StoredBillingModelContext,
) -> AppState {
    state_with_quota_context_and_wallet(quota, context, sample_wallet("user-1", 30.0))
}

fn state_with_quota_context_and_wallet(
    quota: UserDailyQuotaAvailabilityRecord,
    context: StoredBillingModelContext,
    wallet: StoredWalletSnapshot,
) -> AppState {
    let mut preferences =
        aether_data_contracts::repository::users::StoredUserPreferenceRecord::default_for_user(
            "user-1",
        );
    preferences.allow_wallet_overage = quota.allow_wallet_overage;
    let candidate_repository =
        Arc::new(InMemoryMinimalCandidateSelectionReadRepository::seed(vec![
            sample_row(),
        ]));
    let billing_repository = Arc::new(FixedBillingReadRepository::new(quota, context));
    let data = GatewayDataState::with_minimal_candidate_selection_and_billing_for_tests(
        candidate_repository,
        billing_repository,
    )
    .with_user_preferences_for_tests([preferences]);
    AppState::new()
        .expect("state should build")
        .with_data_state_for_tests(data)
        .with_auth_wallets_for_tests(vec![wallet])
}

fn execution_plan(body: serde_json::Value, api_format: &str) -> ExecutionPlan {
    ExecutionPlan {
        target: Default::default(),
        request_id: "request-1".to_string(),
        candidate_id: Some("candidate-1".to_string()),
        provider_name: Some("OpenAI".to_string()),
        provider_id: "provider-1".to_string(),
        endpoint_id: "endpoint-1".to_string(),
        key_id: "key-1".to_string(),
        method: "POST".to_string(),
        url: "https://api.openai.com/v1/responses".to_string(),
        headers: BTreeMap::new(),
        content_type: Some("application/json".to_string()),
        content_encoding: None,
        body: RequestBody::from_json(body),
        stream: false,
        client_api_format: api_format.to_string(),
        provider_api_format: api_format.to_string(),
        model_name: Some("gpt-5".to_string()),
        proxy: None,
        transport_profile: None,
        timeouts: None,
    }
}

fn billing_report_context() -> serde_json::Value {
    json!({
        "model_id": "model-1",
        "global_model_name": "gpt-5"
    })
}

fn estimate_from_billing_context(
    context: &StoredBillingModelContext,
    api_format: &str,
    input_tokens: i64,
    max_output_tokens: Option<i64>,
) -> Option<f64> {
    let mut estimate = aether_billing::BillingAuthorizationEstimateInput::new("chat", input_tokens);
    estimate.api_format = Some(api_format.to_string());
    estimate.max_output_tokens = max_output_tokens;
    aether_billing::BillingService::new()
        .estimate_authorization_cost_upper_bound(
            &aether_billing::BillingModelPricingSnapshot::from(context),
            &estimate,
        )
        .expect("estimate should calculate")
}

fn billing_context_with_pricing(
    default_tiered_pricing: Option<serde_json::Value>,
    model_tiered_pricing: Option<serde_json::Value>,
    rate_multipliers: Option<serde_json::Value>,
    billing_type: Option<&str>,
) -> StoredBillingModelContext {
    StoredBillingModelContext::new(
        "provider-1".to_string(),
        billing_type.map(ToOwned::to_owned),
        Some("key-1".to_string()),
        rate_multipliers,
        Some(60),
        "global-model-1".to_string(),
        "gpt-5".to_string(),
        None,
        None,
        default_tiered_pricing,
        Some("model-1".to_string()),
        Some("gpt-5-upstream".to_string()),
        None,
        None,
        model_tiered_pricing,
    )
    .expect("billing context should build")
}

fn sample_wallet(user_id: &str, balance: f64) -> StoredWalletSnapshot {
    StoredWalletSnapshot::new(
        format!("wallet-{user_id}"),
        Some(user_id.to_string()),
        None,
        balance,
        0.0,
        "finite".to_string(),
        "USD".to_string(),
        "active".to_string(),
        balance,
        0.0,
        0.0,
        0.0,
        100,
    )
    .expect("wallet should build")
}

fn quota_availability(
    remaining_usd: f64,
    allow_wallet_overage: bool,
) -> UserDailyQuotaAvailabilityRecord {
    UserDailyQuotaAvailabilityRecord {
        has_active_daily_quota: true,
        total_quota_usd: remaining_usd,
        used_usd: 0.0,
        remaining_usd,
        allow_wallet_overage,
    }
}

#[derive(Debug)]
struct FixedBillingReadRepository {
    quota: UserDailyQuotaAvailabilityRecord,
    context: StoredBillingModelContext,
    quota_calls: Arc<AtomicUsize>,
    model_context_by_model_id_calls: Arc<AtomicUsize>,
}

impl FixedBillingReadRepository {
    fn new(quota: UserDailyQuotaAvailabilityRecord, context: StoredBillingModelContext) -> Self {
        Self {
            quota,
            context,
            quota_calls: Arc::new(AtomicUsize::new(0)),
            model_context_by_model_id_calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn with_counters(
        quota: UserDailyQuotaAvailabilityRecord,
        context: StoredBillingModelContext,
        quota_calls: Arc<AtomicUsize>,
        model_context_by_model_id_calls: Arc<AtomicUsize>,
    ) -> Self {
        Self {
            quota,
            context,
            quota_calls,
            model_context_by_model_id_calls,
        }
    }
}

#[async_trait]
impl BillingReadRepository for FixedBillingReadRepository {
    async fn find_model_context(
        &self,
        _provider_id: &str,
        _provider_api_key_id: Option<&str>,
        _global_model_name: &str,
    ) -> Result<Option<StoredBillingModelContext>, DataLayerError> {
        Ok(Some(self.context.clone()))
    }

    async fn find_model_context_by_model_id(
        &self,
        _provider_id: &str,
        _provider_api_key_id: Option<&str>,
        _model_id: &str,
    ) -> Result<Option<StoredBillingModelContext>, DataLayerError> {
        self.model_context_by_model_id_calls
            .fetch_add(1, Ordering::AcqRel);
        Ok(Some(self.context.clone()))
    }

    async fn find_user_daily_quota_availability(
        &self,
        _user_id: &str,
    ) -> Result<Option<UserDailyQuotaAvailabilityRecord>, DataLayerError> {
        self.quota_calls.fetch_add(1, Ordering::AcqRel);
        Ok(Some(self.quota.clone()))
    }
}

mod cache;
mod capacity;
mod pricing;
mod validation;
