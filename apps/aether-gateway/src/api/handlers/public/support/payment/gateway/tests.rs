use super::{CreateCheckoutSessionInput, PaymentGatewayRegistry};
use chrono::Utc;

#[test]
fn registry_resolves_builtin_mock_adapters() {
    assert!(PaymentGatewayRegistry::get("alipay").is_some());
    assert!(PaymentGatewayRegistry::get("wechat").is_some());
    assert!(PaymentGatewayRegistry::get("manual").is_some());
    assert!(PaymentGatewayRegistry::get("unknown").is_none());
}

#[test]
fn builtin_mock_checkout_payloads_keep_existing_frontend_keys() {
    let adapter = PaymentGatewayRegistry::get("wechat").expect("adapter should exist");
    let checkout = adapter
        .create_checkout_session(&CreateCheckoutSessionInput {
            order_no: "po_test".to_string(),
            amount_usd: 12.5,
            expires_at: Utc::now(),
        })
        .expect("checkout should build");
    let payload = checkout
        .gateway_response
        .as_object()
        .expect("gateway response should be object");

    for key in ["gateway_order_id", "payment_url", "qr_code", "expires_at"] {
        assert!(
            payload.contains_key(key),
            "mock checkout payload should contain {key}"
        );
    }
}
