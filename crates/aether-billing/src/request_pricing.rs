//! Capture trusted request facts before dispatch. The only inputs to the
//! customer price are server-side policy and resolved eligibility.
use aether_usage_contracts::facts::{
    BILLING_MULTIPLIER_SNAPSHOT_METADATA_KEY, ROUTING_GROUP_BILLING_MULTIPLIER_METADATA_KEY,
    ROUTING_GROUP_ID_METADATA_KEY, ROUTING_GROUP_NAME_METADATA_KEY,
};
use serde_json::{Map, Value};

use crate::{BillingMultiplierSnapshot, PricingError};

/// Borrowed values, never the client payload or headers. The customer and
/// model identifiers are available to policy, but are not copied into factors.
#[derive(Clone, Copy)]
pub struct RequestPricing<'a> {
    pub user_id: &'a str,
    pub standalone_key: bool,
    pub global_model_id: Option<&'a str>,
    pub provider_id: &'a str,
    pub routing_group_id: Option<&'a str>,
    pub routing_group_name: Option<&'a str>,
    pub routing_multiplier: Option<f64>,
}

impl RequestPricing<'_> {
    /// Default policy. Keep existing users at their configured route rate.
    /// Additional plan or campaign rules can use the same capture path below.
    pub fn record(&self, metadata: &mut Map<String, Value>) {
        self.record_with(metadata, [])
            .expect("a validated routing multiplier is a valid standalone price");
    }

    /// Supply only adjustments resolved by billing. Reserved or duplicate
    /// names and non-finite factors fail before the metadata is changed.
    pub fn record_with(
        &self,
        metadata: &mut Map<String, Value>,
        adjustments: impl IntoIterator<Item = (String, f64)>,
    ) -> Result<(), PricingError> {
        let route = self
            .routing_multiplier
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(1.0);
        let snapshot = BillingMultiplierSnapshot::for_request(route, adjustments)?;
        let value = serde_json::to_value(snapshot).map_err(|_| PricingError::InvalidSnapshot)?;
        metadata.insert(
            ROUTING_GROUP_BILLING_MULTIPLIER_METADATA_KEY.into(),
            Value::from(route),
        );
        metadata.insert(BILLING_MULTIPLIER_SNAPSHOT_METADATA_KEY.into(), value);
        for (key, value) in [
            (ROUTING_GROUP_ID_METADATA_KEY, self.routing_group_id),
            (ROUTING_GROUP_NAME_METADATA_KEY, self.routing_group_name),
        ] {
            if let Some(value) = value {
                metadata.insert(key.into(), Value::String(value.to_owned()));
            } else {
                metadata.remove(key);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aether_usage_contracts::facts::customer_pricing;
    use serde_json::json;

    fn request() -> RequestPricing<'static> {
        RequestPricing {
            user_id: "member",
            standalone_key: false,
            global_model_id: Some("text"),
            provider_id: "provider",
            routing_group_id: None,
            routing_group_name: None,
            routing_multiplier: Some(1.5),
        }
    }

    #[test]
    fn replay_uses_the_original_eligibility_and_rejects_reserved_names_atomically() {
        let request = request();
        let mut metadata = Map::from_iter([
            ("routing_group_id".into(), json!("old-group")),
            ("routing_group_name".into(), json!("old-name")),
            ("billing_multiplier_snapshot".into(), json!(null)),
        ]);
        request
            .record_with(
                &mut metadata,
                [("plan".into(), 0.8), ("campaign".into(), 0.5)],
            )
            .unwrap();
        assert!(!metadata.contains_key("routing_group_id"));
        assert!(!metadata.contains_key("routing_group_name"));
        let saved = Value::Object(metadata.clone());
        assert!(request
            .record_with(&mut metadata, [("routing_group".into(), 0.0)])
            .is_err());
        assert_eq!(saved.as_object(), Some(&metadata));
        request.record(&mut metadata);
        let original = customer_pricing(Some(&saved)).unwrap();
        let next = customer_pricing(Some(&Value::Object(metadata))).unwrap();
        assert_eq!(original.upper_bound_usd(Some(10.0)), Ok(Some(6.0)));
        assert_eq!(original.charge_usd(Some(10.0), Some(2.0)), Ok(6.0));
        assert_eq!(next.charge_usd(Some(10.0), Some(2.0)), Ok(15.0));
    }
}
