//! An opt-in example. Run with cargo run -p aether-billing --example discounted_request.
use aether_billing::{PricingError, RequestPricing};
use aether_usage_contracts::facts::customer_pricing;
use serde_json::{Map, Value};

fn capture(
    request: RequestPricing<'_>,
    member: bool,
    admitted_at: u64,
) -> Result<Value, PricingError> {
    let plan = (member && !request.standalone_key).then(|| ("plan".into(), 0.8));
    let promo = ((100..200).contains(&admitted_at) && request.global_model_id == Some("text"))
        .then(|| ("campaign_spring".into(), 0.5));
    let mut metadata = Map::new();
    request.record_with(&mut metadata, plan.into_iter().chain(promo))?;
    Ok(Value::Object(metadata))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let request = RequestPricing {
        user_id: "member",
        standalone_key: false,
        global_model_id: Some("text"),
        provider_id: "provider",
        routing_group_id: Some("standard"),
        routing_group_name: Some("Standard"),
        routing_multiplier: Some(1.5),
    };
    let during = capture(request, true, 100)?;
    let expired = capture(request, true, 200)?;
    let quote = customer_pricing(Some(&during))?;
    let estimate = quote.upper_bound_usd(Some(10.0))?;
    let upstream = 2.0;
    let charged = quote.charge_usd(Some(8.0), Some(upstream))?;
    let later = customer_pricing(Some(&expired))?.charge_usd(Some(8.0), Some(upstream))?;
    assert_eq!((estimate, charged, later), (Some(6.0), 4.8, 9.6));
    println!("estimated USD {estimate:?}, charged USD {charged:.2}, provider USD {upstream:.2}, after campaign USD {later:.2}");
    Ok(())
}
