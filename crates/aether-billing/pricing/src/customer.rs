use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PricingError {
    #[error("invalid billing multiplier snapshot")]
    InvalidSnapshot,
    #[error("customer billing cost must be finite and non-negative")]
    InvalidAmount,
    #[error("missing billable usage cost")]
    MissingCost,
}

/// Immutable customer pricing factors. Provider Key rates belong to upstream cost,
/// not this snapshot. Add future factors (for example `user_group`) at admission.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BillingMultiplierSnapshot {
    version: u32,
    factors: BTreeMap<String, f64>,
    multiplier: f64,
}

impl BillingMultiplierSnapshot {
    pub fn from_factors(factors: BTreeMap<String, f64>) -> Result<Self, PricingError> {
        let multiplier = Self::product(&factors)?;
        Ok(Self {
            version: 1,
            factors,
            multiplier,
        })
    }

    /// Only trusted, server-resolved factors belong here. They are frozen before dispatch.
    pub fn for_request(
        routing_group: f64,
        adjustments: impl IntoIterator<Item = (String, f64)>,
    ) -> Result<Self, PricingError> {
        let mut factors = BTreeMap::from([("routing_group".to_string(), routing_group)]);
        for (key, factor) in adjustments {
            if factors.len() == 16 || factors.insert(key, factor).is_some() {
                return Err(PricingError::InvalidSnapshot);
            }
        }
        Self::from_factors(factors)
    }

    fn product(factors: &BTreeMap<String, f64>) -> Result<f64, PricingError> {
        if factors.len() > 16
            || factors.iter().any(|(name, value)| {
                name.is_empty()
                    || name.len() > 64
                    || !name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                    || !value.is_finite()
                    || *value < 0.0
            })
        {
            return Err(PricingError::InvalidSnapshot);
        }
        let multiplier = if factors.values().any(|value| *value == 0.0) {
            0.0
        } else {
            factors.values().product::<f64>()
        };
        if !multiplier.is_finite() {
            return Err(PricingError::InvalidSnapshot);
        }
        Ok(multiplier)
    }

    pub fn validate(&self) -> Result<(), PricingError> {
        let expected = Self::product(&self.factors)?;
        if self.version != 1 || self.multiplier != expected {
            return Err(PricingError::InvalidSnapshot);
        }
        Ok(())
    }

    pub fn multiplier(&self) -> f64 {
        self.multiplier
    }

    pub fn cost(&self, base_cost: f64) -> Result<f64, PricingError> {
        self.validate()?;
        crate::Usd::from_price(base_cost, self.multiplier)
            .map(crate::Usd::as_f64)
            .ok_or(PricingError::InvalidAmount)
    }
}

/// Legacy records paid the provider-adjusted amount. Once a snapshot exists, the
/// base price is mandatory and provider-side discounts never change the charge.
#[derive(Clone, Debug, PartialEq)]
pub enum CustomerPricing {
    Legacy,
    Captured(BillingMultiplierSnapshot),
}

impl From<Option<BillingMultiplierSnapshot>> for CustomerPricing {
    fn from(snapshot: Option<BillingMultiplierSnapshot>) -> Self {
        snapshot.map_or(Self::Legacy, Self::Captured)
    }
}

impl CustomerPricing {
    pub fn uses_base_price(&self) -> bool {
        matches!(self, Self::Captured(_))
    }

    pub fn charge_usd(
        &self,
        base_cost_usd: Option<f64>,
        provider_cost_usd: Option<f64>,
    ) -> Result<f64, PricingError> {
        match self {
            Self::Captured(snapshot) => {
                snapshot.cost(base_cost_usd.ok_or(PricingError::MissingCost)?)
            }
            Self::Legacy => {
                let cost = provider_cost_usd.ok_or(PricingError::MissingCost)?;
                if !cost.is_finite() {
                    return Err(PricingError::InvalidAmount);
                }
                Ok(cost.max(0.0))
            }
        }
    }

    /// The caller must validate the model configuration even for a free request.
    pub fn upper_bound_usd(&self, estimate: Option<f64>) -> Result<Option<f64>, PricingError> {
        match self {
            Self::Captured(snapshot) if snapshot.multiplier() == 0.0 => {
                snapshot.validate()?;
                Ok(Some(0.0))
            }
            _ => estimate
                .map(|cost| self.charge_usd(Some(cost), Some(cost)))
                .transpose(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discounts_are_frozen_once_and_use_the_same_basis_for_admission_and_settlement() {
        let original = BillingMultiplierSnapshot::for_request(
            2.0,
            [("plan".into(), 0.75), ("promotion".into(), 0.5)],
        )
        .unwrap();
        let bytes = serde_json::to_vec(&original).unwrap();
        let captured = CustomerPricing::Captured(serde_json::from_slice(&bytes).unwrap());
        let new_rate =
            CustomerPricing::Captured(BillingMultiplierSnapshot::for_request(3.0, []).unwrap());
        assert_eq!(captured.upper_bound_usd(Some(10.0)), Ok(Some(7.5)));
        assert_eq!(captured.charge_usd(Some(10.0), Some(2.0)), Ok(7.5));
        assert_eq!(captured.charge_usd(Some(10.0), None), Ok(7.5));
        assert_eq!(
            captured.charge_usd(None, Some(2.0)),
            Err(PricingError::MissingCost)
        );
        assert_eq!(new_rate.charge_usd(Some(10.0), Some(2.0)), Ok(30.0));
        assert_eq!(
            CustomerPricing::Legacy.charge_usd(Some(10.0), Some(2.0)),
            Ok(2.0)
        );
        assert_eq!(
            CustomerPricing::Legacy.charge_usd(Some(10.0), None),
            Err(PricingError::MissingCost)
        );
    }

    #[test]
    fn a_free_promotion_still_requires_a_valid_snapshot() {
        let free = CustomerPricing::Captured(
            BillingMultiplierSnapshot::for_request(2.0, [("promotion".into(), 0.0)]).unwrap(),
        );
        assert_eq!(free.upper_bound_usd(None), Ok(Some(0.0)));
        assert_eq!(free.charge_usd(Some(42.0), Some(3.0)), Ok(0.0));
        assert!(
            BillingMultiplierSnapshot::for_request(1.0, [("routing_group".into(), 0.0)]).is_err()
        );
        assert!(BillingMultiplierSnapshot::for_request(
            1.0,
            [("plan".into(), 0.5), ("plan".into(), 0.2),]
        )
        .is_err());
        let invalid: BillingMultiplierSnapshot =
            serde_json::from_str(r#"{"version":1,"multiplier":0,"factors":{"routing_group":2}}"#)
                .unwrap();
        assert!(CustomerPricing::Captured(invalid)
            .upper_bound_usd(None)
            .is_err());
    }
}
