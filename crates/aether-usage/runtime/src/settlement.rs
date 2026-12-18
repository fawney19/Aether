use std::sync::OnceLock;

use aether_data_contracts::repository::billing::nonnegative_usd_to_usage_policy_cost_units;
use aether_data_contracts::repository::settlement::{
    ReconcileUsagePolicyCostInput, StoredUsagePolicyCostReservation, StoredUsageSettlement,
    UsagePolicyCostReservationState, UsageSettlementInput,
};
use aether_data_contracts::repository::usage::PLAN_USAGE_RESERVATION_DEFERRED_METADATA_KEY;
use aether_data_contracts::repository::usage::{
    billing_multiplier_snapshot, cancelled_request_fee_is_billable, customer_pricing,
    StoredRequestUsageAudit,
};
use aether_data_contracts::{DataLayerError, DataLayerError::InvalidInput};
use async_trait::async_trait;

use crate::event::{UsageEvent, UsageEventType};
use crate::keyed_lock::{KeyedAsyncLockPool, KeyedLock};

#[async_trait]
pub trait UsageSettlementWriter: Send + Sync {
    fn has_usage_settlement_writer(&self) -> bool;

    async fn reconcile_usage_policy_cost(
        &self,
        _input: ReconcileUsagePolicyCostInput,
    ) -> Result<Option<StoredUsagePolicyCostReservation>, DataLayerError> {
        Ok(None)
    }

    async fn settle_usage(
        &self,
        input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError>;
}

pub async fn reconcile_usage_policy_cost_for_event(
    writer: &dyn UsageSettlementWriter,
    event: &UsageEvent,
) -> Result<(), DataLayerError> {
    reconcile_usage_policy_cost_for_event_with_result(writer, event)
        .await
        .map(|_| ())
}

pub(crate) struct ReconciledUsagePolicyCost(ReconcileUsagePolicyCostInput);

pub(crate) async fn reconcile_usage_policy_cost_for_event_with_result(
    writer: &dyn UsageSettlementWriter,
    event: &UsageEvent,
) -> Result<Option<ReconciledUsagePolicyCost>, DataLayerError> {
    if !writer.has_usage_settlement_writer() {
        return Ok(None);
    }
    let terminal_state = match event.event_type {
        UsageEventType::Completed => UsagePolicyCostReservationState::Finalized,
        UsageEventType::Cancelled
            if cancelled_request_fee_is_billable(event.data.request_metadata.as_ref()) =>
        {
            UsagePolicyCostReservationState::Finalized
        }
        UsageEventType::Failed | UsageEventType::Cancelled => {
            UsagePolicyCostReservationState::Released
        }
        UsageEventType::Pending | UsageEventType::Streaming => return Ok(None),
    };
    if plan_usage_reservation_reconciliation_is_deferred(event.data.request_metadata.as_ref()) {
        return Ok(None);
    }
    let Some(subject_id) = event.data.user_id.as_deref().and_then(non_empty_trimmed) else {
        return Ok(None);
    };
    let Some(reservation_token) = event_usage_policy_reservation_token(event) else {
        return Ok(None);
    };
    let actual_cost_units = if terminal_state == UsagePolicyCostReservationState::Finalized {
        let actual_cost_usd = customer_pricing(event.data.request_metadata.as_ref())?
            .charge_usd(event.data.total_cost_usd, event.data.actual_total_cost_usd)
            .map_err(|error| InvalidInput(error.to_string()))?;
        nonnegative_usd_to_usage_policy_cost_units(actual_cost_usd).ok_or_else(|| {
            InvalidInput("usage policy settlement cost exceeds the supported range".to_string())
        })?
    } else {
        0
    };

    let input = ReconcileUsagePolicyCostInput {
        request_id: event.request_id.clone(),
        subject_id: subject_id.to_string(),
        reservation_token: reservation_token.to_string(),
        actual_cost_units,
        terminal_state,
        finalized_at_unix_secs: event.timestamp_ms / 1_000,
    };
    let stored = writer.reconcile_usage_policy_cost(input.clone()).await?;
    // A successful call alone is insufficient: None or a different existing terminal
    // reservation must not suppress reconciliation of the subsequent stored usage row.
    let matches = stored.is_some_and(|stored| {
        stored.request_id == input.request_id
            && stored.subject_id == input.subject_id
            && stored.reservation_token == input.reservation_token
            && stored.actual_cost_units == Some(input.actual_cost_units)
            && stored.state == input.terminal_state
            && stored.finalized_at_unix_secs == Some(input.finalized_at_unix_secs)
    });
    Ok(matches.then_some(ReconciledUsagePolicyCost(input)))
}

pub async fn settle_usage_if_needed(
    writer: &dyn UsageSettlementWriter,
    usage: &StoredRequestUsageAudit,
) -> Result<(), DataLayerError> {
    settle_usage_with_reconciled_cost(writer, usage, None).await
}

pub(crate) async fn settle_usage_after_upsert(
    writer: &dyn UsageSettlementWriter,
    usage: &StoredRequestUsageAudit,
    event: &UsageEvent,
) -> Result<(), DataLayerError> {
    // Different admissions can share a client request id. Finalize that event's
    // own server-issued reservation without borrowing the other admission's rate.
    if event_usage_policy_reservation_token(event).is_some()
        && event_usage_policy_reservation_token(event) != usage_policy_reservation_token(usage)
        && !plan_usage_reservation_reconciliation_is_deferred(event.data.request_metadata.as_ref())
    {
        let billable = event.event_type == UsageEventType::Completed
            || (event.event_type == UsageEventType::Cancelled
                && cancelled_request_fee_is_billable(event.data.request_metadata.as_ref()));
        if billable
            && billing_multiplier_snapshot(event.data.request_metadata.as_ref())?.is_none()
            && billing_multiplier_snapshot(usage.request_metadata.as_ref())?.is_some()
        {
            return Err(InvalidInput(
                "colliding usage admission is missing its own billing multiplier snapshot"
                    .to_string(),
            ));
        }
        reconcile_usage_policy_cost_for_event(writer, event).await?;
    }
    settle_usage_if_needed(writer, usage).await
}

pub(crate) async fn settle_usage_with_reconciled_cost(
    writer: &dyn UsageSettlementWriter,
    usage: &StoredRequestUsageAudit,
    reconciled: Option<ReconciledUsagePolicyCost>,
) -> Result<(), DataLayerError> {
    if !writer.has_usage_settlement_writer() {
        return Ok(());
    }
    if !matches!(usage.status.as_str(), "completed" | "failed" | "cancelled") {
        return Ok(());
    }

    let billing_cost_usd = customer_pricing(usage.request_metadata.as_ref())?
        .charge_usd(
            Some(usage.total_cost_usd),
            Some(usage.actual_total_cost_usd),
        )
        .map_err(|error| InvalidInput(error.to_string()))?;

    let finalized_at_unix_secs = usage
        .finalized_at_unix_secs
        .or(Some(usage.updated_at_unix_secs));
    let settlement_key = usage_settlement_lock_key_for_usage(usage);
    let settlement_lock = usage_settlement_lock(&settlement_key);
    let _guard = settlement_lock.lock().await;

    // Cost reservations are tied to a server-issued per-request token. Legacy usage rows do not
    // have that token, so they must continue through wallet settlement without touching a cost
    // reservation selected only by the client-visible request id.
    if !plan_usage_reservation_reconciliation_is_deferred(usage.request_metadata.as_ref()) {
        if let (Some(subject_id), Some(reservation_token)) = (
            usage.user_id.as_deref().and_then(non_empty_trimmed),
            usage_policy_reservation_token(usage),
        ) {
            let (terminal_state, actual_cost_units) = if usage.status == "completed"
                || (usage.status == "cancelled"
                    && cancelled_request_fee_is_billable(usage.request_metadata.as_ref()))
            {
                (
                    UsagePolicyCostReservationState::Finalized,
                    nonnegative_usd_to_usage_policy_cost_units(billing_cost_usd).ok_or_else(
                        || {
                            InvalidInput(
                                "usage policy settlement cost exceeds the supported range"
                                    .to_string(),
                            )
                        },
                    )?,
                )
            } else {
                (UsagePolicyCostReservationState::Released, 0)
            };
            let input = ReconcileUsagePolicyCostInput {
                request_id: usage.request_id.clone(),
                subject_id: subject_id.to_string(),
                reservation_token: reservation_token.to_string(),
                actual_cost_units,
                terminal_state,
                finalized_at_unix_secs: finalized_at_unix_secs
                    .unwrap_or(usage.updated_at_unix_secs),
            };
            if !reconciled
                .as_ref()
                .is_some_and(|previous| previous.0 == input)
            {
                let _ = writer.reconcile_usage_policy_cost(input).await?;
            }
        }
    }

    if usage.billing_status != "pending"
        || (usage.status == "cancelled"
            && !cancelled_request_fee_is_billable(usage.request_metadata.as_ref()))
    {
        return Ok(());
    }
    let input = UsageSettlementInput {
        request_id: usage.request_id.clone(),
        user_id: usage.user_id.clone(),
        api_key_id: usage.api_key_id.clone(),
        api_key_is_standalone: usage_api_key_is_standalone(usage),
        provider_id: usage.provider_id.clone(),
        status: usage.status.clone(),
        billing_status: usage.billing_status.clone(),
        total_cost_usd: finite_cost(usage.total_cost_usd)?,
        actual_total_cost_usd: finite_cost(usage.actual_total_cost_usd)?,
        billing_cost_usd: Some(billing_cost_usd),
        finalized_at_unix_secs,
    };
    let _ = writer.settle_usage(input).await?;
    Ok(())
}

fn plan_usage_reservation_reconciliation_is_deferred(metadata: Option<&serde_json::Value>) -> bool {
    metadata
        .and_then(serde_json::Value::as_object)
        .and_then(|metadata| metadata.get(PLAN_USAGE_RESERVATION_DEFERRED_METADATA_KEY))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

fn usage_settlement_lock(key: &str) -> KeyedLock<'_> {
    static LOCKS: OnceLock<KeyedAsyncLockPool> = OnceLock::new();
    LOCKS.get_or_init(KeyedAsyncLockPool::default).lock_for(key)
}

fn usage_settlement_lock_key_for_usage(usage: &StoredRequestUsageAudit) -> String {
    if usage_api_key_is_standalone(usage) {
        if let Some(api_key_id) = usage.api_key_id.as_deref().and_then(non_empty_trimmed) {
            return format!("api-key:{api_key_id}");
        }
    }
    if let Some(user_id) = usage.user_id.as_deref().and_then(non_empty_trimmed) {
        return format!("user:{user_id}");
    }
    if let Some(api_key_id) = usage.api_key_id.as_deref().and_then(non_empty_trimmed) {
        return format!("api-key:{api_key_id}");
    }
    format!("request:{}", usage.request_id.trim())
}

fn non_empty_trimmed(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

fn usage_api_key_is_standalone(usage: &StoredRequestUsageAudit) -> bool {
    usage
        .request_metadata
        .as_ref()
        .and_then(|metadata| metadata.get("api_key_is_standalone"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

fn usage_policy_reservation_token(usage: &StoredRequestUsageAudit) -> Option<&str> {
    if usage
        .request_metadata
        .as_ref()
        .and_then(|metadata| metadata.get("plan_wallet_fallback"))
        .and_then(serde_json::Value::as_bool)
        == Some(true)
    {
        return None;
    }
    usage
        .request_metadata
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .and_then(|metadata| metadata.get("plan_usage_reservation_token"))
        .and_then(serde_json::Value::as_str)
        .and_then(non_empty_trimmed)
}

fn event_usage_policy_reservation_token(event: &UsageEvent) -> Option<&str> {
    if event
        .data
        .request_metadata
        .as_ref()
        .and_then(|metadata| metadata.get("plan_wallet_fallback"))
        .and_then(serde_json::Value::as_bool)
        == Some(true)
    {
        return None;
    }
    event
        .data
        .request_metadata
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .and_then(|metadata| metadata.get("plan_usage_reservation_token"))
        .and_then(serde_json::Value::as_str)
        .and_then(non_empty_trimmed)
}

fn finite_cost(value: f64) -> Result<f64, DataLayerError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(InvalidInput(
            "wallet settlement cost must be finite".to_string(),
        ))
    }
}
#[cfg(test)]
mod tests;
