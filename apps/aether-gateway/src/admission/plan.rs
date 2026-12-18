//! Request admission orchestration. Pure limit and window rules live in aether-admission.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub(crate) use aether_admission::plans::EffectivePlanUsagePolicy;
use aether_admission::plans::{
    self, durable_request_rule, runtime_cost_rule, runtime_request_rule, EffectiveRequestRule,
    Entitlement, PlanError,
};
use aether_data_contracts::repository::billing::{
    nonnegative_usd_to_usage_policy_cost_units, UsagePolicyWindow, UserPlanEntitlementRecord,
    USAGE_POLICY_COST_UNITS_PER_USD,
};
use aether_data_contracts::repository::settlement::{
    ReconcileUsagePolicyCostInput, ReleaseUsagePolicyRequestAdmissionInput,
    ReserveUsagePolicyCostInput, ReserveUsagePolicyCostOutcome, ReserveUsagePolicyRequestInput,
    ReserveUsagePolicyRequestOutcome, UsagePolicyCostReservationState, UsagePolicyCostWindow,
    UsagePolicyRequestWindow,
};
use aether_runtime_base::AdmissionPermit;
use aether_runtime_state::{
    RuntimeSemaphoreConfig, RuntimeSemaphoreError, UsageLimitCheck, UsageLimitInput,
    UsageLimitReleaseInput, UsageLimitRule,
};
use tracing::warn;

use crate::api::control::GatewayControlDecision;
use crate::{AppState, GatewayError};

const POLICY_CACHE_TTL: Duration = Duration::from_secs(5);
const CONCURRENCY_GATE: &str = "plan_usage_concurrency";
const COST_RESERVATION_TTL_SECS: u64 = 24 * 60 * 60;
const COST_RESERVATION_SAFE_HISTORY_SECS: u64 = 32 * 24 * 60 * 60;

use super::AttemptPricing;
mod requests;
mod reservations;
#[cfg(test)]
mod tests;

pub(crate) use requests::{
    check_and_acquire_http_plan_usage_policy, check_and_acquire_plan_usage_policy_admission,
};
use reservations::wallet_fallback_available;
pub(crate) use reservations::{
    reserve_admitted_http_plan_usage_policy_cost, reserve_admitted_plan_usage_policy_cost,
    PlanCostReservation,
};

#[derive(Debug, Clone)]
pub(crate) struct PlanUsagePolicySnapshot {
    pub(crate) admitted_at_unix_secs: u64,
    subject_id: Arc<str>,
    policy: Arc<EffectivePlanUsagePolicy>,
    admission_event_id: Arc<str>,
    wallet_fallback: Arc<AtomicBool>,
}

impl PlanUsagePolicySnapshot {
    #[cfg(test)]
    fn for_admission(
        subject_id: &str,
        policy: EffectivePlanUsagePolicy,
        admitted_at_unix_secs: u64,
    ) -> Option<Self> {
        if policy.cost_rules.is_empty() {
            return None;
        }
        Some(Self {
            admitted_at_unix_secs,
            subject_id: subject_id.to_string().into(),
            policy: Arc::new(policy),
            admission_event_id: "".into(),
            wallet_fallback: Arc::new(AtomicBool::new(false)),
        })
    }

    fn with_admission(
        subject_id: &str,
        policy: Arc<EffectivePlanUsagePolicy>,
        admitted_at_unix_secs: u64,
        event_id: &str,
        wallet_fallback: bool,
    ) -> Option<Self> {
        if policy.cost_rules.is_empty() && !wallet_fallback {
            return None;
        }
        Some(Self {
            admitted_at_unix_secs,
            subject_id: subject_id.into(),
            policy,
            admission_event_id: event_id.into(),
            wallet_fallback: Arc::new(AtomicBool::new(wallet_fallback)),
        })
    }

    pub(crate) fn uses_wallet_fallback(&self) -> bool {
        self.wallet_fallback.load(Ordering::Acquire)
    }

    pub(crate) fn requires_cost_reservation(&self) -> bool {
        !self.policy.cost_rules.is_empty() && !self.uses_wallet_fallback()
    }

    pub(crate) fn new_reservation_context(&self) -> PlanUsageReservationContext {
        PlanUsageReservationContext {
            active: Default::default(),
            policy_snapshot: self.clone(),
            token: if self.requires_cost_reservation() {
                uuid::Uuid::new_v4().to_string().into()
            } else {
                Arc::default()
            },
        }
    }

    pub(crate) fn subject_id(&self) -> &str {
        self.subject_id.as_ref()
    }

    pub(crate) fn policy(&self) -> &EffectivePlanUsagePolicy {
        self.policy.as_ref()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PlanUsageReservationContext {
    active: Arc<std::sync::Mutex<Option<PlanCostReservation>>>,
    policy_snapshot: PlanUsagePolicySnapshot,
    token: Arc<str>,
}

impl PlanUsageReservationContext {
    #[cfg(test)]
    pub(crate) fn for_test(
        subject_id: impl Into<Arc<str>>,
        token: impl Into<Arc<str>>,
        admitted_at_unix_secs: u64,
        policy: EffectivePlanUsagePolicy,
    ) -> Self {
        Self {
            active: Default::default(),
            policy_snapshot: PlanUsagePolicySnapshot {
                admitted_at_unix_secs,
                subject_id: subject_id.into(),
                policy: Arc::new(policy),
                admission_event_id: "".into(),
                wallet_fallback: Arc::new(AtomicBool::new(false)),
            },
            token: token.into(),
        }
    }

    pub(crate) fn subject_id(&self) -> &str {
        self.policy_snapshot.subject_id()
    }

    pub(crate) fn snapshot(&self) -> &PlanUsagePolicySnapshot {
        &self.policy_snapshot
    }

    pub(crate) fn token(&self) -> &str {
        self.token.as_ref()
    }

    pub(crate) fn policy(&self) -> &EffectivePlanUsagePolicy {
        self.policy_snapshot.policy()
    }

    pub(crate) const fn admitted_at_unix_secs(&self) -> u64 {
        self.policy_snapshot.admitted_at_unix_secs
    }

    pub(crate) fn uses_wallet_fallback(&self) -> bool {
        self.policy_snapshot.uses_wallet_fallback()
    }
}

#[derive(Debug)]
pub(crate) struct HttpPlanUsageAdmission {
    pub(crate) permit: Option<AdmissionPermit>,
    pub(crate) reservation_context: Option<PlanUsageReservationContext>,
}

#[derive(Debug)]
pub(crate) struct PlanUsageAdmission {
    pub(crate) permit: Option<AdmissionPermit>,
    pub(crate) policy_snapshot: Option<PlanUsagePolicySnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlanUsagePolicyRejection {
    pub(crate) metric: &'static str,
    pub(crate) limit: f64,
    pub(crate) retry_after: u64,
    pub(crate) window: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PlanUsageCostReservationOutcome {
    NotRequired,
    Reserved(PlanCostReservation),
    WalletFallback,
    Rejected(PlanUsagePolicyRejection),
}

#[derive(Debug)]
pub(crate) enum PlanUsageAdmissionError {
    Rejected(PlanUsagePolicyRejection),
    Runtime(RuntimeSemaphoreError),
    Gateway(GatewayError),
}

impl From<GatewayError> for PlanUsageAdmissionError {
    fn from(value: GatewayError) -> Self {
        Self::Gateway(value)
    }
}

fn plan_usage_auth_context(
    decision: &GatewayControlDecision,
) -> Option<&crate::identity::GatewayControlAuthContext> {
    decision.auth_context.as_ref().filter(|auth| {
        decision.route_class.as_deref() == Some("ai_public")
            && !auth.admin_bypass_limits
            && !auth.api_key_is_standalone
    })
}

fn request_rule_uses_runtime_state(rule: &&EffectiveRequestRule) -> bool {
    matches!(rule.window, UsagePolicyWindow::Rolling { seconds } if seconds <= 60)
}

async fn load_effective_policy(
    state: &AppState,
    user_id: &str,
    now_unix_secs: u64,
) -> Result<Arc<EffectivePlanUsagePolicy>, GatewayError> {
    state
        .auth_plan_usage_policy_cache
        .get_or_load_if(
            user_id.to_owned(),
            POLICY_CACHE_TTL,
            |policy| {
                policy
                    .valid_until_unix_secs
                    .is_none_or(|until| now_unix_secs < until)
            },
            || async move {
                let _permit = state.acquire_auth_snapshot_load_gate().await?;
                let entitlements = state
                    .list_user_plan_entitlements(user_id)
                    .await?
                    .unwrap_or_default();
                compile_effective_policy(&entitlements, now_unix_secs)
                    .map(|policy| Some(Arc::new(policy)))
            },
        )
        .await
        .map(Option::unwrap_or_default)
}

fn policy_error(error: PlanError) -> GatewayError {
    GatewayError::Internal(error.to_string())
}

fn compile_effective_policy(
    entitlements: &[UserPlanEntitlementRecord],
    now_unix_secs: u64,
) -> Result<EffectivePlanUsagePolicy, GatewayError> {
    if entitlements.is_empty() {
        return Ok(EffectivePlanUsagePolicy::default());
    }
    let timezone = std::env::var("APP_TIMEZONE")
        .ok()
        .and_then(|zone| zone.trim().parse().ok())
        .unwrap_or(chrono_tz::Asia::Shanghai);
    let records = entitlements.iter().map(|record| Entitlement {
        id: &record.id,
        active: record.status == "active",
        starts_at_unix_secs: record.starts_at_unix_secs,
        expires_at_unix_secs: record.expires_at_unix_secs,
        entitlements_snapshot: &record.entitlements_snapshot,
    });
    plans::compile_effective_policy(records, timezone, now_unix_secs).map_err(policy_error)
}
