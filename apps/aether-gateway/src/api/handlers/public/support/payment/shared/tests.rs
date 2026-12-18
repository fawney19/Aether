use super::{
    payment_callback_mark_failed_response, payment_callback_namespaced_key,
    payment_callback_persistence_projection, payment_callback_secret_is_strong,
    payment_callback_success_response, NormalizedPaymentCallbackRequest,
};
use axum::body::to_bytes;
use serde_json::json;

#[test]
fn payment_callback_secret_rejects_short_or_obviously_low_entropy_values() {
    assert!(!payment_callback_secret_is_strong("callback-secret-test"));
    assert!(!payment_callback_secret_is_strong(&"a".repeat(64)));
    assert!(!payment_callback_secret_is_strong(
        "0123456789abcdef\n0123456789abcdef"
    ));
    assert!(payment_callback_secret_is_strong(
        "test-callback-secret-0123456789abcdef"
    ));
}

#[test]
fn payment_callback_key_namespace_is_canonical_and_bounded() {
    assert_eq!(
        payment_callback_namespaced_key(" MANUAL ", "event-1"),
        "manual:event-1"
    );

    let first = payment_callback_namespaced_key("MANUAL", &"a".repeat(128));
    let second = payment_callback_namespaced_key("manual", &"b".repeat(128));
    assert!(first.starts_with("manual:"));
    assert!(first.chars().count() <= 128);
    assert_ne!(first, second);
}

#[tokio::test]
async fn payment_callback_responses_are_fixed_and_do_not_expose_processing_state() {
    let response = payment_callback_mark_failed_response();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body should read");
    let payload: serde_json::Value = serde_json::from_slice(&body).expect("body should be JSON");
    assert_eq!(
        payload,
        json!({ "ok": false, "error": "payment callback rejected" })
    );

    let response = payment_callback_success_response();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body should read");
    let payload: serde_json::Value = serde_json::from_slice(&body).expect("body should be JSON");
    assert_eq!(payload, json!({ "ok": true }));
}

#[test]
fn payment_callback_persistence_projection_excludes_arbitrary_signed_payload() {
    let payload = NormalizedPaymentCallbackRequest {
        callback_key: "event-1".to_string(),
        order_no: Some("po_1".to_string()),
        gateway_order_id: Some("gateway-1".to_string()),
        amount_usd: 10.0,
        pay_amount: Some(72.0),
        pay_currency: Some("CNY".to_string()),
        exchange_rate: Some(7.2),
        payload: json!({
            "payload": {
                "client_secret": "pi_1_secret_replayable",
                "customer_email": "payer@example.com",
                "authorization": "Bearer upstream-secret"
            }
        }),
    };

    let debug = format!("{payload:?}");
    assert!(debug.contains("[REDACTED]"));
    for secret in [
        "event-1",
        "pi_1_secret_replayable",
        "payer@example.com",
        "upstream-secret",
    ] {
        assert!(!debug.contains(secret), "debug output leaked {secret}");
    }

    let projected = payment_callback_persistence_projection("manual", &payload, true);
    assert_eq!(projected["gateway"], "manual");
    assert_eq!(projected["order_no"], "po_1");
    assert_eq!(projected["gateway_order_id"], "gateway-1");
    assert_eq!(projected["pay_currency"], "CNY");
    assert!(projected.get("status").is_none());
    let encoded = projected.to_string();
    for forbidden in [
        "client_secret",
        "replayable",
        "customer_email",
        "payer@example.com",
        "authorization",
        "upstream-secret",
    ] {
        assert!(!encoded.contains(forbidden), "persisted {forbidden}");
    }

    let rejected = payment_callback_persistence_projection("manual", &payload, false);
    assert_eq!(rejected["signature_valid"], false);
    assert!(rejected.get("status").is_none());
}
