use async_trait::async_trait;

use crate::repository::billing::MAX_USAGE_POLICY_TOTAL_RULES;

const MAX_USAGE_POLICY_LEDGER_ID_BYTES: usize = 128;

pub use aether_admission::plans::UsagePolicyRequestWindow;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReserveUsagePolicyRequestInput {
    pub request_id: String,
    pub subject_id: String,
    pub event_token: String,
    pub admitted_at_unix_secs: u64,
    /// Exclusive timestamp after which this admission cannot affect any supplied window and its
    /// idempotency tombstone may be deleted safely.
    pub retain_until_unix_secs: u64,
    pub windows: Vec<UsagePolicyRequestWindow>,
}

impl ReserveUsagePolicyRequestInput {
    pub fn validate(&self) -> Result<(), crate::DataLayerError> {
        validate_bounded_id(&self.request_id, "usage policy request_id")?;
        validate_bounded_id(&self.subject_id, "usage policy subject_id")?;
        validate_bounded_id(&self.event_token, "usage policy event_token")?;
        validate_database_u64(self.admitted_at_unix_secs, "usage policy admitted_at")?;
        validate_database_u64(self.retain_until_unix_secs, "usage policy retain_until")?;
        if self.windows.is_empty() || self.windows.len() > MAX_USAGE_POLICY_TOTAL_RULES {
            return Err(crate::DataLayerError::InvalidInput(format!(
                "usage policy request admission requires 1 to {MAX_USAGE_POLICY_TOTAL_RULES} windows"
            )));
        }
        for (index, window) in self.windows.iter().enumerate() {
            validate_database_u64(
                window.starts_at_unix_secs,
                &format!("usage policy request window {index} start"),
            )?;
            validate_database_u64(
                window.ends_at_unix_secs,
                &format!("usage policy request window {index} end"),
            )?;
            validate_database_u64(
                window.limit_requests,
                &format!("usage policy request window {index} limit"),
            )?;
            if window.limit_requests == 0
                || window.starts_at_unix_secs >= window.ends_at_unix_secs
                || self.admitted_at_unix_secs < window.starts_at_unix_secs
                || self.admitted_at_unix_secs >= window.ends_at_unix_secs
            {
                return Err(crate::DataLayerError::InvalidInput(format!(
                    "usage policy request window {index} does not contain admission or has invalid bounds"
                )));
            }
            if self.retain_until_unix_secs < window.ends_at_unix_secs {
                return Err(crate::DataLayerError::InvalidInput(format!(
                    "usage policy request retain_until precedes window {index} end"
                )));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsagePolicyRequestAdmissionState {
    Active,
    Released,
}

impl UsagePolicyRequestAdmissionState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Released => "released",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "active" => Some(Self::Active),
            "released" => Some(Self::Released),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ReserveUsagePolicyRequestOutcome {
    Allowed,
    Rejected {
        window_index: usize,
        limit_requests: u64,
        used_requests: u64,
    },
    AlreadyReleased,
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReleaseUsagePolicyRequestAdmissionInput {
    pub request_id: String,
    pub subject_id: String,
    pub event_token: String,
    pub released_at_unix_secs: u64,
}

impl ReleaseUsagePolicyRequestAdmissionInput {
    pub fn validate(&self) -> Result<(), crate::DataLayerError> {
        validate_bounded_id(&self.request_id, "usage policy request_id")?;
        validate_bounded_id(&self.subject_id, "usage policy subject_id")?;
        validate_bounded_id(&self.event_token, "usage policy event_token")?;
        validate_database_u64(self.released_at_unix_secs, "usage policy released_at")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StoredUsagePolicyRequestAdmission {
    pub request_id: String,
    pub subject_id: String,
    pub event_token: String,
    pub admitted_at_unix_secs: u64,
    pub retain_until_unix_secs: u64,
    pub state: UsagePolicyRequestAdmissionState,
    pub released_at_unix_secs: Option<u64>,
}

pub use aether_admission::plans::UsagePolicyCostWindow;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReserveUsagePolicyCostInput {
    pub request_id: String,
    pub subject_id: String,
    pub reservation_token: String,
    pub admitted_at_unix_secs: u64,
    pub reserved_cost_units: u64,
    pub reservation_expires_at_unix_secs: u64,
    /// Exclusive timestamp after which this reservation can no longer affect any future window
    /// and its idempotency tombstone may be deleted safely.
    pub retain_until_unix_secs: u64,
    pub windows: Vec<UsagePolicyCostWindow>,
}

impl ReserveUsagePolicyCostInput {
    pub fn validate(&self) -> Result<(), crate::DataLayerError> {
        validate_bounded_id(&self.request_id, "usage policy request_id")?;
        validate_bounded_id(&self.subject_id, "usage policy subject_id")?;
        validate_bounded_id(&self.reservation_token, "usage policy reservation_token")?;
        validate_cost_units(self.reserved_cost_units, "reserved_cost_units")?;
        if self.reservation_expires_at_unix_secs <= self.admitted_at_unix_secs {
            return Err(crate::DataLayerError::InvalidInput(
                "usage policy reservation must expire after admission".to_string(),
            ));
        }
        if self.retain_until_unix_secs < self.reservation_expires_at_unix_secs {
            return Err(crate::DataLayerError::InvalidInput(
                "usage policy retain_until must not precede reservation expiry".to_string(),
            ));
        }
        if self.windows.is_empty() || self.windows.len() > MAX_USAGE_POLICY_TOTAL_RULES {
            return Err(crate::DataLayerError::InvalidInput(format!(
                "usage policy reservation requires 1 to {MAX_USAGE_POLICY_TOTAL_RULES} windows"
            )));
        }
        for (index, window) in self.windows.iter().enumerate() {
            validate_non_empty_id(
                &window.window_id,
                &format!("usage policy window {index} id"),
            )?;
            validate_cost_units(
                window.limit_cost_units,
                &format!("usage policy window {index} limit_cost_units"),
            )?;
            if window.limit_cost_units == 0
                || window.starts_at_unix_secs >= window.ends_at_unix_secs
                || self.admitted_at_unix_secs < window.starts_at_unix_secs
                || self.admitted_at_unix_secs >= window.ends_at_unix_secs
            {
                return Err(crate::DataLayerError::InvalidInput(format!(
                    "usage policy window {index} does not contain admission or has invalid bounds"
                )));
            }
            if self.windows[..index]
                .iter()
                .any(|previous| previous.window_id == window.window_id)
            {
                return Err(crate::DataLayerError::InvalidInput(format!(
                    "usage policy window {index} duplicates window_id {}",
                    window.window_id
                )));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsagePolicyCostReservationState {
    Reserved,
    Finalized,
    Released,
}

impl UsagePolicyCostReservationState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reserved => "reserved",
            Self::Finalized => "finalized",
            Self::Released => "released",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "reserved" => Some(Self::Reserved),
            "finalized" => Some(Self::Finalized),
            "released" => Some(Self::Released),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ReserveUsagePolicyCostOutcome {
    Allowed {
        reserved_cost_units: u64,
        additional_reserved_cost_units: u64,
    },
    Rejected {
        window_index: usize,
        limit_cost_units: u64,
        used_cost_units: u64,
    },
    AlreadyTerminal {
        state: UsagePolicyCostReservationState,
    },
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReconcileUsagePolicyCostInput {
    pub request_id: String,
    pub subject_id: String,
    pub reservation_token: String,
    pub actual_cost_units: u64,
    pub terminal_state: UsagePolicyCostReservationState,
    pub finalized_at_unix_secs: u64,
}

impl ReconcileUsagePolicyCostInput {
    pub fn validate(&self) -> Result<(), crate::DataLayerError> {
        validate_bounded_id(&self.request_id, "usage policy request_id")?;
        validate_bounded_id(&self.subject_id, "usage policy subject_id")?;
        validate_bounded_id(&self.reservation_token, "usage policy reservation_token")?;
        validate_cost_units(self.actual_cost_units, "actual_cost_units")?;
        match self.terminal_state {
            UsagePolicyCostReservationState::Reserved => Err(crate::DataLayerError::InvalidInput(
                "usage policy reconciliation requires a terminal state".to_string(),
            )),
            UsagePolicyCostReservationState::Released if self.actual_cost_units != 0 => {
                Err(crate::DataLayerError::InvalidInput(
                    "released usage policy reservations must have zero actual cost".to_string(),
                ))
            }
            UsagePolicyCostReservationState::Finalized
            | UsagePolicyCostReservationState::Released => Ok(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StoredUsagePolicyCostReservation {
    pub request_id: String,
    pub subject_id: String,
    pub reservation_token: String,
    pub admitted_at_unix_secs: u64,
    pub reserved_cost_units: u64,
    pub actual_cost_units: Option<u64>,
    pub state: UsagePolicyCostReservationState,
    pub reservation_expires_at_unix_secs: u64,
    pub retain_until_unix_secs: u64,
    pub finalized_at_unix_secs: Option<u64>,
}

fn validate_non_empty_id(value: &str, field: &str) -> Result<(), crate::DataLayerError> {
    if value.trim().is_empty() {
        return Err(crate::DataLayerError::InvalidInput(format!(
            "{field} must not be empty"
        )));
    }
    Ok(())
}

fn validate_bounded_id(value: &str, field: &str) -> Result<(), crate::DataLayerError> {
    validate_non_empty_id(value, field)?;
    if value.len() > MAX_USAGE_POLICY_LEDGER_ID_BYTES {
        return Err(crate::DataLayerError::InvalidInput(format!(
            "{field} exceeds {MAX_USAGE_POLICY_LEDGER_ID_BYTES} bytes"
        )));
    }
    Ok(())
}

fn validate_database_u64(value: u64, field: &str) -> Result<(), crate::DataLayerError> {
    if value > i64::MAX as u64 {
        return Err(crate::DataLayerError::InvalidInput(format!(
            "{field} exceeds the database integer range"
        )));
    }
    Ok(())
}

fn validate_cost_units(value: u64, field: &str) -> Result<(), crate::DataLayerError> {
    if value > i64::MAX as u64 {
        return Err(crate::DataLayerError::InvalidInput(format!(
            "{field} exceeds the database integer range"
        )));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct UsageSettlementInput {
    pub request_id: String,
    pub user_id: Option<String>,
    pub api_key_id: Option<String>,
    #[serde(default)]
    pub api_key_is_standalone: bool,
    pub provider_id: Option<String>,
    pub status: String,
    pub billing_status: String,
    pub total_cost_usd: f64,
    pub actual_total_cost_usd: f64,
    /// Customer charge after all captured billing factors, independent of upstream cost.
    /// Missing values retain the legacy charge based on `actual_total_cost_usd`.
    #[serde(default)]
    pub billing_cost_usd: Option<f64>,
    pub finalized_at_unix_secs: Option<u64>,
}

impl UsageSettlementInput {
    pub fn validate(&self) -> Result<(), crate::DataLayerError> {
        if self.request_id.trim().is_empty() {
            return Err(crate::DataLayerError::InvalidInput(
                "settlement request_id cannot be empty".to_string(),
            ));
        }
        if self.status.trim().is_empty() || self.billing_status.trim().is_empty() {
            return Err(crate::DataLayerError::InvalidInput(
                "settlement status cannot be empty".to_string(),
            ));
        }
        if !self.total_cost_usd.is_finite() || !self.actual_total_cost_usd.is_finite() {
            return Err(crate::DataLayerError::InvalidInput(
                "settlement cost must be finite".to_string(),
            ));
        }
        if self
            .billing_cost_usd
            .is_some_and(|value| !value.is_finite() || value < 0.0)
        {
            return Err(crate::DataLayerError::InvalidInput(
                "settlement billing_cost_usd must be finite and non-negative".to_string(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StoredUsageSettlement {
    pub request_id: String,
    pub wallet_id: Option<String>,
    pub billing_status: String,
    pub wallet_balance_before: Option<f64>,
    pub wallet_balance_after: Option<f64>,
    pub wallet_recharge_balance_before: Option<f64>,
    pub wallet_recharge_balance_after: Option<f64>,
    pub wallet_gift_balance_before: Option<f64>,
    pub wallet_gift_balance_after: Option<f64>,
    pub provider_monthly_used_usd: Option<f64>,
    pub finalized_at_unix_secs: Option<u64>,
}

#[async_trait]
pub trait SettlementWriteRepository: Send + Sync {
    async fn reserve_usage_policy_request(
        &self,
        input: ReserveUsagePolicyRequestInput,
    ) -> Result<ReserveUsagePolicyRequestOutcome, crate::DataLayerError>;

    async fn release_usage_policy_request_admission(
        &self,
        input: ReleaseUsagePolicyRequestAdmissionInput,
    ) -> Result<Option<StoredUsagePolicyRequestAdmission>, crate::DataLayerError>;

    async fn cleanup_usage_policy_request_admissions(
        &self,
        now_unix_secs: u64,
        batch_size: usize,
    ) -> Result<usize, crate::DataLayerError> {
        let _ = (now_unix_secs, batch_size);
        Ok(0)
    }

    async fn reserve_usage_policy_cost(
        &self,
        input: ReserveUsagePolicyCostInput,
    ) -> Result<ReserveUsagePolicyCostOutcome, crate::DataLayerError>;

    async fn reconcile_usage_policy_cost(
        &self,
        input: ReconcileUsagePolicyCostInput,
    ) -> Result<Option<StoredUsagePolicyCostReservation>, crate::DataLayerError>;

    async fn cleanup_usage_policy_cost_reservations(
        &self,
        now_unix_secs: u64,
        batch_size: usize,
    ) -> Result<usize, crate::DataLayerError> {
        let _ = (now_unix_secs, batch_size);
        Ok(0)
    }

    async fn settle_usage(
        &self,
        input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, crate::DataLayerError>;
}

pub trait SettlementRepository: SettlementWriteRepository + Send + Sync {}

impl<T> SettlementRepository for T where T: SettlementWriteRepository + Send + Sync {}

impl StoredUsageSettlement {
    pub fn for_request(
        request_id: String,
        billing_status: String,
        finalized_at_unix_secs: Option<u64>,
    ) -> Self {
        Self {
            request_id,
            billing_status,
            finalized_at_unix_secs,
            wallet_id: None,
            wallet_balance_before: None,
            wallet_balance_after: None,
            wallet_recharge_balance_before: None,
            wallet_recharge_balance_after: None,
            wallet_gift_balance_before: None,
            wallet_gift_balance_after: None,
            provider_monthly_used_usd: None,
        }
    }

    pub fn record_wallet(
        &mut self,
        id: String,
        change: &aether_wallet::WalletChange,
    ) -> Result<(), crate::DataLayerError> {
        let total = |wallet: aether_wallet::WalletBalance| {
            wallet
                .total()
                .map_err(|error| crate::DataLayerError::UnexpectedValue(error.to_string()))
        };
        self.wallet_balance_before = Some(total(change.before)?.as_f64());
        self.wallet_balance_after = Some(total(change.after)?.as_f64());
        self.wallet_recharge_balance_before = Some(change.before.recharge.as_f64());
        self.wallet_recharge_balance_after = Some(change.after.recharge.as_f64());
        self.wallet_gift_balance_before = Some(change.before.gift.as_f64());
        self.wallet_gift_balance_after = Some(change.after.gift.as_f64());
        self.wallet_id = Some(id);
        Ok(())
    }
}

pub fn settlement_billing_status_for_usage_status(status: &str) -> &'static str {
    match status {
        "completed" | "cancelled" => "settled",
        _ => "void",
    }
}

pub fn settlement_billable_cost_usd(input: &UsageSettlementInput) -> f64 {
    input
        .billing_cost_usd
        .unwrap_or(input.actual_total_cost_usd)
        .max(0.0)
}

#[cfg(test)]
mod tests {
    use super::super::validate_wallet_settlement_values;
    use super::{
        settlement_billable_cost_usd, ReconcileUsagePolicyCostInput, ReserveUsagePolicyCostInput,
        ReserveUsagePolicyRequestInput, UsagePolicyCostReservationState, UsagePolicyCostWindow,
        UsagePolicyRequestWindow, UsageSettlementInput,
    };

    #[test]
    fn rejects_invalid_settlement_input() {
        let input = UsageSettlementInput {
            request_id: "".to_string(),
            user_id: None,
            api_key_id: None,
            api_key_is_standalone: false,
            provider_id: None,
            status: "completed".to_string(),
            billing_status: "pending".to_string(),
            total_cost_usd: 0.1,
            actual_total_cost_usd: 0.1,
            billing_cost_usd: None,
            finalized_at_unix_secs: None,
        };
        assert!(input.validate().is_err());
    }

    #[test]
    fn explicit_customer_charge_is_validated_independently_of_upstream_cost() {
        let mut input: UsageSettlementInput = serde_json::from_value(serde_json::json!({
            "request_id": "billing-charge",
            "user_id": "user-1",
            "api_key_id": null,
            "provider_id": "provider-1",
            "status": "completed",
            "billing_status": "pending",
            "total_cost_usd": 2.0,
            "actual_total_cost_usd": 0.5,
            "finalized_at_unix_secs": null,
        }))
        .expect("legacy settlement input should deserialize");
        assert_eq!(input.billing_cost_usd, None);
        assert_eq!(settlement_billable_cost_usd(&input), 0.5);
        assert!(input.validate().is_ok());

        for charge in [3.0, 0.0] {
            input.billing_cost_usd = Some(charge);
            assert!(input.validate().is_ok());
            assert_eq!(settlement_billable_cost_usd(&input), charge);
            assert_eq!(input.actual_total_cost_usd, 0.5);
            assert_eq!(
                serde_json::from_value::<UsageSettlementInput>(
                    serde_json::to_value(&input).unwrap()
                )
                .unwrap(),
                input
            );
        }

        for charge in [-0.01, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            input.billing_cost_usd = Some(charge);
            assert!(input.validate().is_err());
        }
    }

    #[test]
    fn wallet_settlement_values_reject_corruption_and_overflow() {
        assert!(validate_wallet_settlement_values(-3.0, 0.0, 12.0, 1.0).is_ok());
        for (recharge, gift, consumed, additional) in [
            (f64::NAN, 0.0, 0.0, 1.0),
            (f64::INFINITY, 0.0, 0.0, 1.0),
            (0.0, f64::NAN, 0.0, 1.0),
            (0.0, -0.01, 0.0, 1.0),
            (0.0, 0.0, f64::INFINITY, 1.0),
            (0.0, 0.0, -0.01, 1.0),
            (0.0, 0.0, 0.0, f64::NAN),
            (f64::MAX, f64::MAX, 0.0, 1.0),
            (0.0, 0.0, f64::MAX, f64::MAX),
        ] {
            assert!(
                validate_wallet_settlement_values(recharge, gift, consumed, additional).is_err()
            );
        }
    }

    #[test]
    fn validates_request_admission_window_and_retention_bounds() {
        let valid = ReserveUsagePolicyRequestInput {
            request_id: "request-1".to_string(),
            subject_id: "user-1".to_string(),
            event_token: "event-1".to_string(),
            admitted_at_unix_secs: 100,
            retain_until_unix_secs: 200,
            windows: vec![UsagePolicyRequestWindow {
                starts_at_unix_secs: 50,
                ends_at_unix_secs: 200,
                limit_requests: 10,
            }],
        };
        assert!(valid.validate().is_ok());

        let mut invalid_retention = valid.clone();
        invalid_retention.retain_until_unix_secs = 199;
        assert!(invalid_retention.validate().is_err());

        let mut invalid_window = valid;
        invalid_window.windows[0].starts_at_unix_secs = 101;
        assert!(invalid_window.validate().is_err());
    }

    #[test]
    fn usage_policy_cost_ids_match_sql_column_bounds() {
        let bounded = "x".repeat(128);
        let reserve = ReserveUsagePolicyCostInput {
            request_id: bounded.clone(),
            subject_id: bounded.clone(),
            reservation_token: bounded.clone(),
            admitted_at_unix_secs: 100,
            reserved_cost_units: 1,
            reservation_expires_at_unix_secs: 150,
            retain_until_unix_secs: 200,
            windows: vec![UsagePolicyCostWindow {
                window_id: "window-1".to_string(),
                starts_at_unix_secs: 50,
                ends_at_unix_secs: 200,
                limit_cost_units: 10,
            }],
        };
        assert!(reserve.validate().is_ok());

        for field in ["request_id", "subject_id", "reservation_token"] {
            let mut too_long = reserve.clone();
            match field {
                "request_id" => too_long.request_id.push('x'),
                "subject_id" => too_long.subject_id.push('x'),
                "reservation_token" => too_long.reservation_token.push('x'),
                _ => unreachable!(),
            }
            assert!(too_long.validate().is_err(), "{field} must be bounded");
        }

        let reconcile = ReconcileUsagePolicyCostInput {
            request_id: bounded.clone(),
            subject_id: bounded.clone(),
            reservation_token: bounded,
            actual_cost_units: 1,
            terminal_state: UsagePolicyCostReservationState::Finalized,
            finalized_at_unix_secs: 200,
        };
        assert!(reconcile.validate().is_ok());
        for field in ["request_id", "subject_id", "reservation_token"] {
            let mut too_long = reconcile.clone();
            match field {
                "request_id" => too_long.request_id.push('x'),
                "subject_id" => too_long.subject_id.push('x'),
                "reservation_token" => too_long.reservation_token.push('x'),
                _ => unreachable!(),
            }
            assert!(too_long.validate().is_err(), "{field} must be bounded");
        }
    }
}
