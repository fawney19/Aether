use super::{
    build_admin_payment_callback_payload_from_record, build_admin_payment_order_payload,
    prepare_admin_payment_gateway_response_for_storage,
};
use crate::{AdminWalletPaymentOrderRecord, GatewayAdminPaymentCallbackView};
use serde_json::json;

#[test]
fn admin_payment_order_projection_excludes_replayable_gateway_fields() {
    let record = AdminWalletPaymentOrderRecord {
        id: "order-1".to_string(),
        order_no: "merchant-order-1".to_string(),
        wallet_id: "wallet-1".to_string(),
        user_id: Some("user-1".to_string()),
        amount_usd: 10.0,
        pay_amount: Some(72.0),
        pay_currency: Some("CNY".to_string()),
        exchange_rate: Some(7.2),
        refunded_amount_usd: 0.0,
        refundable_amount_usd: 0.0,
        payment_method: "stripe".to_string(),
        gateway_order_id: Some("pi_1".to_string()),
        status: "pending".to_string(),
        gateway_response: Some(json!({
            "gateway": "stripe",
            "intent_id": "pi_1",
            "client_secret": "pi_1_secret_replayable",
            "payment_url": "https://pay.example/checkout?token=secret",
            "payment_params": {"sign": "signed-secret"},
            "customer_email": "payer@example.com"
        })),
        created_at_unix_ms: 1,
        paid_at_unix_secs: None,
        credited_at_unix_secs: None,
        expires_at_unix_secs: None,
    };

    let payload = build_admin_payment_order_payload(&record);
    assert_eq!(payload["has_gateway_response"], true);
    assert_eq!(
        payload.pointer("/gateway_response/gateway"),
        Some(&json!("stripe"))
    );
    assert_eq!(
        payload.pointer("/gateway_response/intent_id"),
        Some(&json!("pi_1"))
    );
    for key in [
        "client_secret",
        "payment_url",
        "payment_params",
        "customer_email",
    ] {
        assert!(payload
            .pointer(&format!("/gateway_response/{key}"))
            .is_none());
    }
}

#[test]
fn admin_payment_order_projection_rejects_nested_or_mistyped_safe_fields() {
    let mut record = AdminWalletPaymentOrderRecord {
        id: "order-1".to_string(),
        order_no: "merchant-order-1".to_string(),
        wallet_id: "wallet-1".to_string(),
        user_id: Some("user-1".to_string()),
        amount_usd: 10.0,
        pay_amount: Some(72.0),
        pay_currency: Some("CNY".to_string()),
        exchange_rate: Some(7.2),
        refunded_amount_usd: 0.0,
        refundable_amount_usd: 0.0,
        payment_method: "stripe".to_string(),
        gateway_order_id: Some("pi_1".to_string()),
        status: "pending".to_string(),
        gateway_response: None,
        created_at_unix_ms: 1,
        paid_at_unix_secs: None,
        credited_at_unix_secs: None,
        expires_at_unix_secs: None,
    };
    record.gateway_response = Some(json!({
        "gateway": {"client_secret": "secret-in-nested-object"},
        "intent_id": ["pi_1", "secret-in-array"],
        "payment_method_types": ["card", {"secret": "nested"}],
        "manual_credit": "secret-in-string",
    }));

    let encoded = build_admin_payment_order_payload(&record).to_string();
    assert!(!encoded.contains("secret-in-nested-object"));
    assert!(!encoded.contains("secret-in-array"));
    assert!(!encoded.contains("nested"));
    assert!(!encoded.contains("secret-in-string"));
}

#[test]
fn admin_payment_gateway_response_is_projected_before_storage() {
    let projected = prepare_admin_payment_gateway_response_for_storage(Some(json!({
        "gateway": "stripe",
        "intent_id": "pi_1",
        "client_secret": "pi_1_secret_replayable",
        "customer": {"email": "payer@example.com"},
        "payment_params": {"authorization": "Bearer secret"},
    })))
    .expect("provided gateway response should remain present");

    assert_eq!(projected, json!({"gateway": "stripe", "intent_id": "pi_1"}));
    let encoded = projected.to_string();
    for forbidden in [
        "client_secret",
        "replayable",
        "customer",
        "payer@example.com",
        "authorization",
        "Bearer secret",
    ] {
        assert!(!encoded.contains(forbidden), "persisted {forbidden}");
    }
}

#[test]
fn admin_payment_callback_projection_does_not_return_raw_payload() {
    let record = GatewayAdminPaymentCallbackView {
        id: "callback-1".to_string(),
        payment_order_id: Some("order-1".to_string()),
        payment_method: "stripe".to_string(),
        callback_key: "stripe:event-1".to_string(),
        order_no: Some("merchant-order-1".to_string()),
        gateway_order_id: Some("pi_1".to_string()),
        payload_hash: Some("hash-1".to_string()),
        signature_valid: true,
        status: "processed".to_string(),
        payload: Some(json!({
            "data": {"object": {"client_secret": "secret", "customer_email": "payer@example.com"}}
        })),
        error_message: None,
        created_at_unix_ms: 1,
        processed_at_unix_secs: Some(1),
    };

    let payload = build_admin_payment_callback_payload_from_record(&record);
    assert_eq!(payload["has_payload"], true);
    assert!(payload["payload"].is_null());
    assert_eq!(payload["payload_summary"]["kind"], "object");
    assert_eq!(payload["payload_summary"]["objects"], 3);
    assert_eq!(payload["payload_summary"]["strings"], 2);
    assert_eq!(payload["payload_summary"]["max_depth"], 4);
    let encoded = payload.to_string();
    assert!(!encoded.contains("customer_email"));
    assert!(!encoded.contains("payer@example.com"));
    assert!(!encoded.contains("client_secret"));
    assert!(!encoded.contains("secret"));
}

#[test]
fn admin_payment_callback_projection_does_not_return_unknown_historical_errors() {
    let record = GatewayAdminPaymentCallbackView {
        id: "callback-1".to_string(),
        payment_order_id: None,
        payment_method: "stripe".to_string(),
        callback_key: "stripe:event-1".to_string(),
        order_no: None,
        gateway_order_id: None,
        payload_hash: None,
        signature_valid: false,
        status: "failed".to_string(),
        payload: None,
        error_message: Some("upstream rejected sk_live_secret_value".to_string()),
        created_at_unix_ms: 1,
        processed_at_unix_secs: Some(1),
    };

    let payload = build_admin_payment_callback_payload_from_record(&record);
    assert_eq!(payload["has_error_message"], true);
    assert_eq!(
        payload["error_message"],
        "payment callback processing failed"
    );
    assert!(!payload.to_string().contains("sk_live_secret_value"));
}
