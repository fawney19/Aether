use super::*;

pub(crate) async fn reserve_admitted_http_plan_usage_policy_cost(
    state: &AppState,
    decision: &GatewayControlDecision,
    pricing: &AttemptPricing<'_>,
    reservation: Option<&PlanUsageReservationContext>,
) -> Result<Option<PlanUsagePolicyRejection>, GatewayError> {
    let Some(reservation) = reservation else {
        return Ok(None);
    };
    let outcome = reserve_admitted_plan_usage_policy_cost(
        state,
        decision,
        pricing,
        Some(&reservation.policy_snapshot),
        Some(reservation.token()),
    )
    .await?;
    match outcome {
        PlanUsageCostReservationOutcome::Reserved(held) => reservation.replace_active(Some(held)),
        PlanUsageCostReservationOutcome::WalletFallback => reservation.replace_active(None),
        PlanUsageCostReservationOutcome::NotRequired => {}
        PlanUsageCostReservationOutcome::Rejected(rejection) => return Ok(Some(rejection)),
    }
    Ok(None)
}

pub(crate) async fn reserve_admitted_plan_usage_policy_cost(
    state: &AppState,
    decision: &GatewayControlDecision,
    pricing: &AttemptPricing<'_>,
    snapshot: Option<&PlanUsagePolicySnapshot>,
    reservation_token: Option<&str>,
) -> Result<PlanUsageCostReservationOutcome, GatewayError> {
    let Some(auth) = plan_usage_auth_context(decision) else {
        return Ok(PlanUsageCostReservationOutcome::NotRequired);
    };
    let Some(snapshot) = snapshot else {
        return Ok(PlanUsageCostReservationOutcome::NotRequired);
    };
    if snapshot.subject_id() != auth.user_id {
        return Err(GatewayError::Internal(
            "plan usage reservation subject does not match the admitted request".to_string(),
        ));
    }
    if snapshot.uses_wallet_fallback() {
        return Ok(PlanUsageCostReservationOutcome::WalletFallback);
    }
    if snapshot.policy().cost_rules.is_empty() {
        return Ok(PlanUsageCostReservationOutcome::NotRequired);
    }
    ensure_cost_policy_usage_runtime_enabled(state.usage_runtime.is_enabled())?;
    let estimated = pricing.upper_bound_usd(state).await?.ok_or_else(|| {
        GatewayError::Internal(
            "a hard plan cost limit is active, but this request cost cannot be estimated safely"
                .into(),
        )
    })?;
    // HTTP retries share their request token. A WebSocket turn needs a new
    // token only if it reaches the actual reservation step.
    let generated;
    let reservation_token = match reservation_token {
        Some(token) => token,
        None => {
            generated = uuid::Uuid::new_v4().to_string();
            &generated
        }
    };
    let plan = pricing.plan;
    let outcome = reserve_plan_usage_policy_cost_with_policy(
        state,
        auth,
        plan,
        estimated,
        snapshot.policy(),
        snapshot.admitted_at_unix_secs,
        reservation_token,
    )
    .await?;
    if !matches!(outcome, PlanUsageCostReservationOutcome::Rejected(_)) {
        return Ok(outcome);
    }
    if !wallet_fallback_available(state, auth, Some(estimated)).await? {
        return Ok(outcome);
    }
    // A previous provider attempt may have reserved a smaller cost. A paid retry must
    // release it, and must not extend the plan's long request-count recovery window.
    release_cost(state, &plan.request_id, &auth.user_id, reservation_token).await?;
    if !snapshot.admission_event_id.is_empty()
        && snapshot
            .policy
            .request_rules
            .iter()
            .any(|rule| !request_rule_uses_runtime_state(&rule))
    {
        state
            .data
            .release_usage_policy_request_admission(ReleaseUsagePolicyRequestAdmissionInput {
                request_id: snapshot.admission_event_id.to_string(),
                subject_id: auth.user_id.clone(),
                event_token: snapshot.admission_event_id.to_string(),
                released_at_unix_secs: crate::infrastructure::clock::current_unix_secs(),
            })
            .await
            .map_err(|error| GatewayError::Internal(error.to_string()))?;
    }
    snapshot.wallet_fallback.store(true, Ordering::Release);
    Ok(PlanUsageCostReservationOutcome::WalletFallback)
}

pub(super) async fn wallet_fallback_available(
    state: &AppState,
    auth: &crate::identity::GatewayControlAuthContext,
    required_cost_usd: Option<f64>,
) -> Result<bool, GatewayError> {
    if !state
        .read_user_preferences(&auth.user_id)
        .await?
        .is_some_and(|preferences| preferences.allow_wallet_overage)
    {
        return Ok(false);
    }
    let wallet = state
        .read_wallet_snapshot_for_auth_uncached(
            &auth.user_id,
            &auth.api_key_id,
            auth.api_key_is_standalone,
        )
        .await?;
    Ok(wallet.is_some_and(|wallet| wallet.funds().can_fund_fallback(required_cost_usd)))
}

async fn reserve_plan_usage_policy_cost_with_policy(
    state: &AppState,
    auth: &crate::identity::GatewayControlAuthContext,
    plan: &aether_contracts::ExecutionPlan,
    estimated_cost_usd: f64,
    policy: &EffectivePlanUsagePolicy,
    admitted_at_unix_secs: u64,
    reservation_token: &str,
) -> Result<PlanUsageCostReservationOutcome, GatewayError> {
    let reserved_cost_units = nonnegative_usd_to_usage_policy_cost_units(estimated_cost_usd)
        .ok_or_else(|| {
            GatewayError::Internal(
                "estimated request cost is outside the supported plan limit range".to_string(),
            )
        })?;
    let runtime_rules = policy
        .cost_rules
        .iter()
        .map(|rule| runtime_cost_rule(rule, admitted_at_unix_secs).map_err(policy_error))
        .collect::<Result<Vec<_>, _>>()?;
    let reservation_expires_at_unix_secs =
        admitted_at_unix_secs.saturating_add(COST_RESERVATION_TTL_SECS);
    let retain_until_unix_secs = runtime_rules
        .iter()
        .map(|rule| rule.influence_ends_at_unix_secs)
        .chain(std::iter::once(reservation_expires_at_unix_secs))
        .chain(std::iter::once(
            admitted_at_unix_secs.saturating_add(COST_RESERVATION_SAFE_HISTORY_SECS),
        ))
        .max()
        .unwrap_or(reservation_expires_at_unix_secs);
    let outcome = state
        .data
        .reserve_usage_policy_cost(ReserveUsagePolicyCostInput {
            request_id: plan.request_id.clone(),
            reservation_token: reservation_token.to_string(),
            subject_id: auth.user_id.clone(),
            admitted_at_unix_secs,
            reserved_cost_units,
            reservation_expires_at_unix_secs,
            retain_until_unix_secs,
            windows: runtime_rules
                .iter()
                .map(|rule| rule.window.clone())
                .collect(),
        })
        .await
        .map_err(|error| GatewayError::Internal(error.to_string()))?
        .ok_or_else(|| {
            GatewayError::Internal(
                "plan cost limits require a settlement write repository".to_string(),
            )
        })?;

    match outcome {
        ReserveUsagePolicyCostOutcome::Allowed { .. } => Ok(
            PlanUsageCostReservationOutcome::Reserved(PlanCostReservation {
                request_id: plan.request_id.clone(),
                candidate_id: plan.candidate_id.clone(),
                subject_id: auth.user_id.clone(),
                token: reservation_token.to_owned(),
            }),
        ),
        ReserveUsagePolicyCostOutcome::Rejected {
            window_index,
            limit_cost_units,
            ..
        } => {
            let rule = runtime_rules.get(window_index).ok_or_else(|| {
                GatewayError::Internal(
                    "usage policy cost reservation returned an invalid window index".to_string(),
                )
            })?;
            Ok(PlanUsageCostReservationOutcome::Rejected(
                PlanUsagePolicyRejection {
                    metric: "actual_cost_usd",
                    limit: limit_cost_units as f64 / USAGE_POLICY_COST_UNITS_PER_USD as f64,
                    retry_after: rule.retry_after,
                    window: rule.label,
                },
            ))
        }
        ReserveUsagePolicyCostOutcome::AlreadyTerminal { state } => {
            Err(GatewayError::Internal(format!(
                "plan cost reservation for request {} is already {}",
                plan.request_id,
                state.as_str()
            )))
        }
        ReserveUsagePolicyCostOutcome::Conflict => Err(GatewayError::Internal(
            "plan cost reservation request identity conflict".to_string(),
        )),
    }
}

/// Exact identity of the successful reservation, independent of a later
/// candidate or a changed control decision. No body, headers or plan are retained.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlanCostReservation {
    pub(crate) request_id: String,
    pub(crate) candidate_id: Option<String>,
    subject_id: String,
    token: String,
}

impl PlanCostReservation {
    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    pub(crate) async fn release(&self, state: &AppState) -> Result<(), GatewayError> {
        release_cost(state, &self.request_id, &self.subject_id, &self.token).await
    }
}

impl PlanUsageReservationContext {
    fn replace_active(&self, held: Option<PlanCostReservation>) {
        *self.active.lock().expect("active plan reservation lock") = held;
    }

    pub(crate) async fn release_active(&self, state: &AppState, reason: &'static str) {
        let Some(held) = self
            .active
            .lock()
            .expect("active plan reservation lock")
            .take()
        else {
            return;
        };
        if let Err(error) = held.release(state).await {
            warn!(
                event_name = "plan_usage_cost_reservation_release_failed",
                log_type = "ops",
                request_id = %held.request_id,
                candidate_id = ?held.candidate_id,
                reason,
                error = ?error,
                "gateway failed to release plan usage cost reservation after terminal capacity failure"
            );
            // Permit a subsequent cleanup attempt without overwriting a newer reservation.
            self.active
                .lock()
                .expect("active plan reservation lock")
                .get_or_insert(held);
        }
    }
}

async fn release_cost(
    state: &AppState,
    request_id: &str,
    subject_id: &str,
    reservation_token: &str,
) -> Result<(), GatewayError> {
    state
        .data
        .reconcile_usage_policy_cost(build_usage_policy_cost_release_input(
            request_id,
            subject_id,
            reservation_token,
            crate::infrastructure::clock::current_unix_secs(),
        ))
        .await
        .map_err(|error| GatewayError::Internal(error.to_string()))?;
    Ok(())
}

pub(super) fn build_usage_policy_cost_release_input(
    request_id: &str,
    subject_id: &str,
    reservation_token: &str,
    finalized_at_unix_secs: u64,
) -> ReconcileUsagePolicyCostInput {
    ReconcileUsagePolicyCostInput {
        request_id: request_id.to_string(),
        subject_id: subject_id.to_string(),
        reservation_token: reservation_token.to_string(),
        actual_cost_units: 0,
        terminal_state: UsagePolicyCostReservationState::Released,
        finalized_at_unix_secs,
    }
}

pub(super) fn ensure_cost_policy_usage_runtime_enabled(enabled: bool) -> Result<(), GatewayError> {
    if enabled {
        Ok(())
    } else {
        Err(GatewayError::Internal(
            "plan cost limits require the usage runtime to be enabled for terminal reconciliation"
                .to_string(),
        ))
    }
}
