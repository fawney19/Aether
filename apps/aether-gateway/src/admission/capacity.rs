use aether_contracts::ExecutionPlan;
use serde_json::Value;
use tokio::sync::OnceCell;

use crate::api::control::GatewayControlDecision;
use crate::identity::{GatewayControlAuthContext, GatewayLocalAuthRejection};
use crate::observability::stage_metrics::observe_gateway_stage_ms;
use crate::wallet::{read_funding, FundingRead};
use crate::{AppState, GatewayError};

use super::plan::PlanUsagePolicySnapshot;
use super::pricing::{
    estimate_execution_plan_cost_upper_bound_usd,
    validate_execution_plan_pricing_configuration_for_plan,
};

/// Lives for exactly one provider attempt. The body, key, route, service tier and
/// captured factors are borrowed together, so a retry must build its own quote.
pub(crate) struct AttemptPricing<'a> {
    pub(crate) plan: &'a ExecutionPlan,
    pub(crate) context: Option<&'a Value>,
    estimate: OnceCell<Option<f64>>,
}

/// WebSocket admission fills in the candidate id after the balance check.
/// Only that bookkeeping step may carry an estimate across a mutable borrow.
pub(crate) struct AttemptEstimate(OnceCell<Option<f64>>);

impl AttemptEstimate {
    pub(crate) fn after_candidate_registration<'a>(
        self,
        plan: &'a ExecutionPlan,
        context: Option<&'a Value>,
    ) -> AttemptPricing<'a> {
        AttemptPricing {
            plan,
            context,
            estimate: self.0,
        }
    }
}

impl<'a> AttemptPricing<'a> {
    pub(crate) fn new(plan: &'a ExecutionPlan, context: Option<&'a Value>) -> Self {
        Self {
            plan,
            context,
            estimate: OnceCell::new(),
        }
    }

    pub(crate) fn into_estimate(self) -> AttemptEstimate {
        AttemptEstimate(self.estimate)
    }

    pub(crate) async fn upper_bound_usd(
        &self,
        state: &AppState,
    ) -> Result<Option<f64>, GatewayError> {
        self.estimate
            .get_or_try_init(|| {
                estimate_execution_plan_cost_upper_bound_usd(state, self.plan, self.context)
            })
            .await
            .copied()
    }

    pub(crate) async fn check_balance(
        &self,
        state: &AppState,
        decision: &GatewayControlDecision,
        policy: Option<&PlanUsagePolicySnapshot>,
    ) -> Result<Option<GatewayLocalAuthRejection>, GatewayError> {
        let started_at = std::time::Instant::now();
        let result = self.check_balance_inner(state, decision, policy).await;
        observe_gateway_stage_ms(
            "auth_capacity_total",
            started_at.elapsed().as_millis() as u64,
        );
        result
    }

    async fn check_balance_inner(
        &self,
        state: &AppState,
        decision: &GatewayControlDecision,
        policy: Option<&PlanUsagePolicySnapshot>,
    ) -> Result<Option<GatewayLocalAuthRejection>, GatewayError> {
        let Some(auth) = decision
            .auth_context
            .as_ref()
            .filter(|auth| auth.local_rejection.is_none())
        else {
            return Ok(None);
        };
        let wallet_only = self
            .context
            .and_then(|context| context.get("plan_wallet_fallback"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let available = if auth.api_key_is_standalone {
            None
        } else {
            available_balance_capacity_usd(state, auth, wallet_only).await?
        };
        let Some(available) = available else {
            // Even unlimited wallets may be subject to a hard plan limit. The
            // estimate already validates pricing, including unbounded requests.
            if policy.is_some_and(PlanUsagePolicySnapshot::requires_cost_reservation) {
                self.upper_bound_usd(state).await?;
            } else {
                validate_execution_plan_pricing_configuration_for_plan(
                    state,
                    self.plan,
                    self.context,
                )
                .await?;
            }
            return Ok(None);
        };
        let estimate = self.upper_bound_usd(state).await?;
        Ok(
            aether_wallet::insufficient_balance(available, estimate).map(|remaining| {
                GatewayLocalAuthRejection::BalanceDenied {
                    remaining: Some(remaining),
                }
            }),
        )
    }
}

pub(crate) async fn execution_plan_balance_capacity_rejection(
    state: &AppState,
    decision: &GatewayControlDecision,
    plan: &ExecutionPlan,
    report_context: Option<&Value>,
) -> Result<Option<GatewayLocalAuthRejection>, GatewayError> {
    AttemptPricing::new(plan, report_context)
        .check_balance(state, decision, None)
        .await
}

pub(super) async fn available_balance_capacity_usd(
    state: &AppState,
    auth: &GatewayControlAuthContext,
    wallet_only: bool,
) -> Result<Option<f64>, GatewayError> {
    let funds = read_funding(
        state,
        &auth.user_id,
        &auth.api_key_id,
        auth.api_key_is_standalone,
        FundingRead::Capacity { wallet_only },
    )
    .await?;
    Ok(funds.capacity_usd(wallet_only))
}
