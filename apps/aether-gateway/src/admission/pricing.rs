use aether_billing::{AuthorizationBounds, BillingModelPricingSnapshot};
use aether_contracts::ExecutionPlan;
use aether_data_contracts::repository::usage::{
    extract_provider_service_tier_from_body, resolve_provider_cache_ttl_minutes,
};
use serde_json::Value;

use crate::observability::stage_metrics::observe_gateway_stage_ms;
use crate::{AppState, GatewayError};

const AUTH_PRICING_VALIDATION_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(5);
// Billing mutations clear this cache locally. The bounded stale window leaves
// room for cross-node propagation without synchronously reloading at every
// short TTL boundary.
const AUTH_CAPACITY_CACHE_STALE_TTL: std::time::Duration = std::time::Duration::from_secs(60);

/// Borrow identifiers on the request path. Only the background refresh winner
/// needs owned data, and it never needs the incoming body, headers or attachments.
pub(super) struct PricingLookup<S> {
    provider_id: S,
    key_id: S,
    model_id: Option<S>,
    global_model_name: Option<S>,
    tier: Option<String>,
}

impl<'a> PricingLookup<&'a str> {
    pub(super) fn for_plan(plan: &'a ExecutionPlan, context: Option<&'a Value>) -> Option<Self> {
        let model_id = report_context_string_field(context, "model_id");
        let global_model_name = report_context_string_field(context, "global_model_name");
        if model_id.is_none() && global_model_name.is_none() {
            return None;
        }
        Some(Self {
            provider_id: &plan.provider_id,
            key_id: &plan.key_id,
            model_id,
            global_model_name,
            tier: extract_provider_service_tier_from_body(plan.body.json_body.as_ref()),
        })
    }

    fn owned(&self) -> PricingLookup<String> {
        PricingLookup {
            provider_id: self.provider_id.to_owned(),
            key_id: self.key_id.to_owned(),
            model_id: self.model_id.map(str::to_owned),
            global_model_name: self.global_model_name.map(str::to_owned),
            tier: self.tier.clone(),
        }
    }

    // A tuple keeps field boundaries unambiguous even for model names containing
    // separators. No customer identifiers or discount factors enter this cache.
    fn key(&self, purpose: impl serde::Serialize) -> String {
        serde_json::to_string(&(
            purpose,
            self.provider_id,
            self.key_id,
            self.model_id,
            self.global_model_name,
            self.tier.as_deref(),
        ))
        .expect("pricing cache keys contain only strings, booleans and integers")
    }

    pub(super) fn validation_key(&self) -> String {
        self.key("validation")
    }

    pub(super) fn estimate_key(
        &self,
        api_format: &str,
        bounds: AuthorizationBounds,
        cache_ttl_minutes: Option<i64>,
        use_base_cost: bool,
    ) -> String {
        self.key((
            api_format,
            bounds.task_type,
            bounds.input_tokens,
            bounds.max_output_tokens,
            cache_ttl_minutes,
            use_base_cost,
        ))
    }

    async fn validate(&self, state: &AppState) -> Result<(), GatewayError> {
        let started_at = std::time::Instant::now();
        let result = self.validate_cached(state).await;
        observe_gateway_stage_ms(
            "auth_capacity_pricing_validation",
            started_at.elapsed().as_millis() as u64,
        );
        result
    }

    async fn validate_cached(&self, state: &AppState) -> Result<(), GatewayError> {
        let capacity_ttl = state.frontdoor_runtime_guards.auth_capacity_cache_ttl;
        if capacity_ttl.is_zero() {
            return self.validate_uncached(state).await.map(|_| ());
        }
        state
            .auth_request_cost_upper_bound_cache
            .get_or_load_once_stale_while_revalidating(
                self.validation_key(),
                capacity_ttl.max(AUTH_PRICING_VALIDATION_CACHE_TTL),
                AUTH_CAPACITY_CACHE_STALE_TTL,
                || self.validate_uncached(state),
                || {
                    let state = state.clone();
                    let lookup = self.owned();
                    async move { lookup.validate_uncached(&state).await }
                },
                crate::infrastructure::cache::CacheLoadObserver::default(),
            )
            .await?;
        Ok(())
    }
}

impl<S: AsRef<str>> PricingLookup<S> {
    async fn load(
        &self,
        state: &AppState,
    ) -> Result<Option<BillingModelPricingSnapshot>, GatewayError> {
        let _permit = state.acquire_auth_snapshot_load_gate().await?;
        let provider_id = self.provider_id.as_ref();
        let key_id = Some(self.key_id.as_ref());
        let result = match (&self.model_id, &self.global_model_name) {
            (Some(id), _) => {
                state
                    .data
                    .find_billing_model_context_by_model_id(provider_id, key_id, id.as_ref())
                    .await
            }
            (None, Some(name)) => {
                state
                    .data
                    .find_billing_model_context(provider_id, key_id, name.as_ref())
                    .await
            }
            (None, None) => return Ok(None),
        };
        result
            .map(|context| context.map(Into::into))
            .map_err(|error| GatewayError::Internal(error.to_string()))
    }

    async fn validate_uncached(&self, state: &AppState) -> Result<Option<f64>, GatewayError> {
        if let Some(context) = self.load(state).await? {
            context
                .validate_authorization_pricing_configuration(self.tier.as_deref())
                .map_err(|error| GatewayError::Internal(error.to_string()))?;
        }
        // Validation keys are disjoint from estimates, including zero-cost requests.
        Ok(Some(0.0))
    }
}

pub(super) async fn validate_execution_plan_pricing_configuration_for_plan(
    state: &AppState,
    plan: &ExecutionPlan,
    report_context: Option<&Value>,
) -> Result<(), GatewayError> {
    if let Some(lookup) = PricingLookup::for_plan(plan, report_context) {
        lookup.validate(state).await?;
    }
    Ok(())
}

pub(super) async fn estimate_execution_plan_cost_upper_bound_usd(
    state: &AppState,
    plan: &ExecutionPlan,
    report_context: Option<&Value>,
) -> Result<Option<f64>, GatewayError> {
    let started_at = std::time::Instant::now();
    let result = async {
        let pricing = aether_data_contracts::repository::usage::customer_pricing(report_context)
            .map_err(|error| GatewayError::Internal(error.to_string()))?;
        let estimate = estimate_execution_plan_cost_upper_bound_usd_inner(
            state,
            plan,
            report_context,
            pricing.uses_base_price(),
        )
        .await?;
        pricing
            .upper_bound_usd(estimate)
            .map_err(|error| GatewayError::Internal(error.to_string()))
    }
    .await;
    observe_gateway_stage_ms(
        "auth_capacity_cost_estimate",
        started_at.elapsed().as_millis() as u64,
    );
    result
}

async fn estimate_execution_plan_cost_upper_bound_usd_inner(
    state: &AppState,
    plan: &ExecutionPlan,
    report_context: Option<&Value>,
    use_base_cost: bool,
) -> Result<Option<f64>, GatewayError> {
    let Some(lookup) = PricingLookup::for_plan(plan, report_context) else {
        return Ok(None);
    };
    let api_format =
        crate::execution::serving::normalize_api_format_alias(&plan.provider_api_format);
    let body = plan.body.json_body.as_ref();
    let image_request = report_context
        .and_then(|context| context.get("image_request"))
        .is_some();
    let Some(bounds) = AuthorizationBounds::for_request(&api_format, body, image_request) else {
        lookup.validate(state).await?;
        return Ok(None);
    };
    let cache_ttl_minutes = resolve_provider_cache_ttl_minutes(
        Some(&api_format),
        plan.model_name.as_deref(),
        lookup.global_model_name,
        body,
    );
    let load = || async {
        let Some(context) = lookup.load(state).await? else {
            return Ok(None);
        };
        bounds
            .estimate(
                context,
                &api_format,
                lookup.tier.as_deref(),
                cache_ttl_minutes,
                use_base_cost,
            )
            .map_err(|error| GatewayError::Internal(error.to_string()))
    };
    let ttl = state.frontdoor_runtime_guards.auth_capacity_cache_ttl;
    if ttl.is_zero() {
        return load().await;
    }
    let key = lookup.estimate_key(&api_format, bounds, cache_ttl_minutes, use_base_cost);
    state
        .auth_request_cost_upper_bound_cache
        .get_or_load(key, ttl, load)
        .await
}

fn report_context_string_field<'a>(
    report_context: Option<&'a Value>,
    key: &str,
) -> Option<&'a str> {
    report_context
        .and_then(|context| context.get(key))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}
