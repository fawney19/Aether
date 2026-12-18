use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

use crate::DataLayerError;

use super::ROUTING_GROUP_BILLING_MULTIPLIER_METADATA_KEY;

pub const BILLING_MULTIPLIER_SNAPSHOT_METADATA_KEY: &str = "billing_multiplier_snapshot";

pub use aether_billing_pricing::{BillingMultiplierSnapshot, CustomerPricing};

pub fn customer_pricing(metadata: Option<&Value>) -> Result<CustomerPricing, DataLayerError> {
    billing_multiplier_snapshot(metadata).map(Into::into)
}

fn invalid_snapshot() -> DataLayerError {
    DataLayerError::InvalidInput("invalid billing multiplier snapshot".to_string())
}

/// None preserves legacy charging. A malformed captured snapshot is an error,
/// never an instruction to silently charge a different rate.
pub fn billing_multiplier_snapshot(
    metadata: Option<&Value>,
) -> Result<Option<BillingMultiplierSnapshot>, DataLayerError> {
    let Some(metadata) = metadata.and_then(Value::as_object) else {
        return Ok(None);
    };
    if let Some(value) = metadata.get(BILLING_MULTIPLIER_SNAPSHOT_METADATA_KEY) {
        let snapshot: BillingMultiplierSnapshot =
            BillingMultiplierSnapshot::deserialize(value).map_err(|_| invalid_snapshot())?;
        snapshot.validate().map_err(|_| invalid_snapshot())?;
        return Ok(Some(snapshot));
    }
    if let Some(value) = metadata.get(ROUTING_GROUP_BILLING_MULTIPLIER_METADATA_KEY) {
        let multiplier = value.as_f64().ok_or_else(invalid_snapshot)?;
        return BillingMultiplierSnapshot::from_factors(BTreeMap::from([(
            "routing_group".to_string(),
            multiplier,
        )]))
        .map(Some)
        .map_err(|_| invalid_snapshot());
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn composes_customer_factors_without_provider_cost_and_freezes_them() {
        let snapshot = BillingMultiplierSnapshot::from_factors(BTreeMap::from([
            ("routing_group".to_string(), 2.0),
            ("user_group".to_string(), 0.75),
        ]))
        .unwrap();
        assert_eq!(snapshot.multiplier(), 1.5);
        assert_eq!(snapshot.cost(10.0).unwrap(), 15.0);
        assert_eq!(snapshot.cost(0.123456789).unwrap(), 0.18518518);
        let metadata = json!({"billing_multiplier_snapshot": snapshot, "routing_group_billing_multiplier": 99, "rate_multiplier": 0.1});
        assert_eq!(
            billing_multiplier_snapshot(Some(&metadata)).unwrap(),
            Some(snapshot)
        );
        assert_eq!(billing_multiplier_snapshot(None).unwrap(), None);
    }

    #[test]
    fn captured_discounts_survive_json_round_trip_without_changing_the_price() {
        for routing in 1..=100 {
            for campaign in 1..=100 {
                let snapshot = BillingMultiplierSnapshot::for_request(
                    f64::from(routing) / 100.0,
                    [("campaign".into(), f64::from(campaign) / 100.0)],
                )
                .unwrap();
                let bytes =
                    serde_json::to_vec(&json!({"billing_multiplier_snapshot": snapshot})).unwrap();
                let replay = serde_json::from_slice(&bytes).unwrap();
                let parsed = billing_multiplier_snapshot(Some(&replay)).unwrap().unwrap();
                assert_eq!(parsed, snapshot, "routing {routing}, campaign {campaign}");
            }
        }
    }

    #[test]
    fn rejects_corrupt_overflowing_snapshots_and_accepts_zero_rates() {
        for factors in [
            BTreeMap::from([("routing_group".into(), -1.0)]),
            BTreeMap::from([("routing_group".into(), f64::INFINITY)]),
            BTreeMap::from([
                ("routing_group".into(), f64::MAX),
                ("user_group".into(), 2.0),
            ]),
        ] {
            assert!(BillingMultiplierSnapshot::from_factors(factors).is_err());
        }
        let zero = BillingMultiplierSnapshot::from_factors(BTreeMap::from([
            ("routing_group".into(), 0.0),
            ("user_group".into(), 2.0),
        ]))
        .unwrap();
        assert_eq!(zero.cost(10.0).unwrap(), 0.0);
        for invalid in [
            Value::Null,
            json!({"version": 2, "factors": {}, "multiplier": 1}),
            json!({"version": 1, "factors": {"routing_group": 2}, "multiplier": 1}),
        ] {
            assert!(billing_multiplier_snapshot(Some(
                &json!({"billing_multiplier_snapshot": invalid})
            ))
            .is_err());
        }
        let doubled = BillingMultiplierSnapshot::from_factors(BTreeMap::from([(
            "routing_group".into(),
            2.0,
        )]))
        .unwrap();
        assert!(doubled.cost(f64::MAX).is_err());
    }
}
