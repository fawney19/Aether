use super::*;

pub(crate) async fn check_and_acquire_plan_usage_policy_admission(
    state: &AppState,
    decision: Option<&GatewayControlDecision>,
    event_id: &str,
    now_unix_ms: u64,
) -> Result<PlanUsageAdmission, PlanUsageAdmissionError> {
    let Some(auth) = decision.and_then(plan_usage_auth_context) else {
        return Ok(PlanUsageAdmission {
            permit: None,
            policy_snapshot: None,
        });
    };

    let admitted_at_unix_secs = now_unix_ms / 1_000;
    let policy = load_effective_policy(state, &auth.user_id, admitted_at_unix_secs).await?;
    let (permit, wallet_fallback) =
        check_and_acquire_compiled_plan_usage_policy(state, auth, &policy, event_id, now_unix_ms)
            .await?;
    let policy_snapshot = PlanUsagePolicySnapshot::with_admission(
        &auth.user_id,
        policy,
        admitted_at_unix_secs,
        event_id,
        wallet_fallback,
    );
    Ok(PlanUsageAdmission {
        permit,
        policy_snapshot,
    })
}

pub(super) async fn check_and_acquire_compiled_plan_usage_policy(
    state: &AppState,
    auth: &crate::identity::GatewayControlAuthContext,
    policy: &EffectivePlanUsagePolicy,
    event_id: &str,
    now_unix_ms: u64,
) -> Result<(Option<AdmissionPermit>, bool), PlanUsageAdmissionError> {
    let daily_quota_exhausted = if !policy.cost_rules.is_empty()
        || policy
            .request_rules
            .iter()
            .any(|rule| !request_rule_uses_runtime_state(&rule))
    {
        state
            .find_user_daily_quota_availability_for_auth(&auth.user_id)
            .await?
            .is_some_and(|quota| quota.has_active_daily_quota && quota.remaining_usd <= 0.0)
    } else {
        false
    };
    let wallet_fallback =
        daily_quota_exhausted && wallet_fallback_available(state, auth, None).await?;
    if policy.request_rules.is_empty() && policy.concurrency_limit.is_none() {
        return Ok((None, wallet_fallback));
    }

    let subject_id = auth.user_id.as_str();

    let now_unix_secs = now_unix_ms / 1_000;

    let plan_permit = if let Some(limit) = policy.concurrency_limit {
        let limit = usize::try_from(limit).map_err(|_| {
            PlanUsageAdmissionError::Gateway(GatewayError::Internal(
                "plan usage concurrency limit exceeds platform capacity".to_string(),
            ))
        })?;
        let gate = state
            .runtime_state
            .keyed_semaphore(
                CONCURRENCY_GATE,
                format!("admission:{CONCURRENCY_GATE}:user:{{{subject_id}}}"),
                limit,
                RuntimeSemaphoreConfig::default(),
            )
            .map_err(PlanUsageAdmissionError::Runtime)?;
        Some(
            gate.try_acquire()
                .await
                .map_err(PlanUsageAdmissionError::Runtime)?,
        )
    } else {
        None
    };

    let (runtime_request_rules, durable_request_rules): (Vec<_>, Vec<_>) = policy
        .request_rules
        .iter()
        .partition(|rule| request_rule_uses_runtime_state(rule));
    let runtime_rules = runtime_request_rules
        .iter()
        .map(|rule| runtime_request_rule(subject_id, rule, now_unix_secs).map_err(policy_error))
        .collect::<Result<Vec<_>, _>>()?;
    // Compile every window before consuming any counters.
    let durable_rules = durable_request_rules
        .iter()
        .filter(|_| !wallet_fallback)
        .map(|rule| durable_request_rule(rule, now_unix_secs).map_err(policy_error))
        .collect::<Result<Vec<_>, _>>()?;
    let runtime_inputs = runtime_rules
        .iter()
        .map(|rule| UsageLimitRule {
            key: rule.key.as_str(),
            limit: rule.limit,
            window_seconds: rule.window_seconds,
            retention_seconds: rule.retention_seconds,
        })
        .collect::<Vec<_>>();

    // Consume the short-lived runtime windows first. If the durable admission below rejects or
    // errors, remove this event from every short window. This ordering bounds a process-crash
    // compensation gap to the QPS/RPM retention (at most 60 seconds) instead of leaking a
    // calendar/subscription-period admission for weeks or months.
    if !runtime_inputs.is_empty() {
        match state
            .runtime_state
            .check_and_consume_usage_limits(UsageLimitInput {
                rules: &runtime_inputs,
                event_id,
                now_unix_ms,
            })
            .await
            .map_err(|error| {
                PlanUsageAdmissionError::Gateway(GatewayError::Internal(error.to_string()))
            })? {
            UsageLimitCheck::Allowed => {}
            UsageLimitCheck::Rejected {
                rule_index,
                limit,
                retry_after,
            } => {
                let rule = runtime_rules.get(rule_index).ok_or_else(|| {
                    PlanUsageAdmissionError::Gateway(GatewayError::Internal(
                        "usage policy runtime returned an invalid rule index".to_string(),
                    ))
                })?;
                return Err(PlanUsageAdmissionError::Rejected(
                    PlanUsagePolicyRejection {
                        metric: "request_count",
                        limit: limit as f64,
                        retry_after: retry_after.min(rule.retry_after).max(1),
                        window: rule.window,
                    },
                ));
            }
        }
    }

    if !durable_rules.is_empty() {
        let retain_until_unix_secs = durable_rules
            .iter()
            .map(|rule| rule.influence_ends_at_unix_secs)
            .chain(std::iter::once(
                now_unix_secs.saturating_add(COST_RESERVATION_SAFE_HISTORY_SECS),
            ))
            .max()
            .unwrap_or(now_unix_secs.saturating_add(COST_RESERVATION_SAFE_HISTORY_SECS));
        let outcome = state
            .data
            .reserve_usage_policy_request(ReserveUsagePolicyRequestInput {
                request_id: event_id.to_string(),
                subject_id: subject_id.to_string(),
                event_token: event_id.to_string(),
                admitted_at_unix_secs: now_unix_secs,
                retain_until_unix_secs,
                windows: durable_rules
                    .iter()
                    .map(|rule| rule.window.clone())
                    .collect(),
            })
            .await;
        let outcome = match outcome {
            Ok(Some(outcome)) => outcome,
            Ok(None) => {
                release_runtime_usage_limits_best_effort(
                    state,
                    &runtime_inputs,
                    event_id,
                    "settlement_writer_unavailable",
                )
                .await;
                return Err(PlanUsageAdmissionError::Gateway(GatewayError::Internal(
                    "long-window plan request limits require a settlement write repository"
                        .to_string(),
                )));
            }
            Err(error) => {
                release_runtime_usage_limits_best_effort(
                    state,
                    &runtime_inputs,
                    event_id,
                    "durable_admission_error",
                )
                .await;
                return Err(PlanUsageAdmissionError::Gateway(GatewayError::Internal(
                    error.to_string(),
                )));
            }
        };
        match outcome {
            ReserveUsagePolicyRequestOutcome::Allowed => {}
            ReserveUsagePolicyRequestOutcome::Rejected {
                window_index,
                limit_requests,
                ..
            } => {
                // Only long quota windows may use paid fallback. Concurrency and
                // short QPS/RPM rules above remain enforced and retain their permit.
                if wallet_fallback_available(state, auth, None).await? {
                    return Ok((AdmissionPermit::from_parts(None, plan_permit), true));
                }
                release_runtime_usage_limits_best_effort(
                    state,
                    &runtime_inputs,
                    event_id,
                    "durable_admission_rejected",
                )
                .await;
                let rule = durable_rules.get(window_index).ok_or_else(|| {
                    PlanUsageAdmissionError::Gateway(GatewayError::Internal(
                        "usage policy request ledger returned an invalid rule index".to_string(),
                    ))
                })?;
                return Err(PlanUsageAdmissionError::Rejected(
                    PlanUsagePolicyRejection {
                        metric: "request_count",
                        limit: limit_requests as f64,
                        retry_after: rule.retry_after,
                        window: rule.label,
                    },
                ));
            }
            ReserveUsagePolicyRequestOutcome::AlreadyReleased => {
                release_runtime_usage_limits_best_effort(
                    state,
                    &runtime_inputs,
                    event_id,
                    "durable_admission_already_released",
                )
                .await;
                return Err(PlanUsageAdmissionError::Gateway(GatewayError::Internal(
                    "plan request admission token is already released".to_string(),
                )));
            }
            ReserveUsagePolicyRequestOutcome::Conflict => {
                release_runtime_usage_limits_best_effort(
                    state,
                    &runtime_inputs,
                    event_id,
                    "durable_admission_conflict",
                )
                .await;
                return Err(PlanUsageAdmissionError::Gateway(GatewayError::Internal(
                    "plan request admission identity conflict".to_string(),
                )));
            }
        }
    }

    Ok((
        AdmissionPermit::from_parts(None, plan_permit),
        wallet_fallback,
    ))
}

pub(crate) async fn check_and_acquire_http_plan_usage_policy(
    state: &AppState,
    decision: Option<&GatewayControlDecision>,
    event_id: &str,
    now_unix_ms: u64,
) -> Result<HttpPlanUsageAdmission, PlanUsageAdmissionError> {
    let PlanUsageAdmission {
        permit,
        policy_snapshot,
    } = check_and_acquire_plan_usage_policy_admission(state, decision, event_id, now_unix_ms)
        .await?;
    Ok(HttpPlanUsageAdmission {
        permit,
        reservation_context: policy_snapshot.map(|policy| policy.new_reservation_context()),
    })
}

async fn release_runtime_usage_limits_best_effort(
    state: &AppState,
    rules: &[UsageLimitRule<'_>],
    event_id: &str,
    reason: &'static str,
) {
    if rules.is_empty() {
        return;
    }
    if let Err(error) = state
        .runtime_state
        .release_usage_limits(UsageLimitReleaseInput { rules, event_id })
        .await
    {
        warn!(
            event_name = "plan_usage_runtime_compensation_failed",
            log_type = "ops",
            event_id,
            reason,
            error = %error,
            "gateway failed to compensate short-window plan usage after durable admission failed"
        );
    }
}
