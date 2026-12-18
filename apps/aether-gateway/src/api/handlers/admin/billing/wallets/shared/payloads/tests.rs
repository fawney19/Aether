use super::admin_wallet_payout_proof_projection;
use serde_json::json;

#[test]
fn admin_refund_proof_projection_removes_historical_gateway_payloads() {
    let proof = json!({
        "channel": "manual",
        "gateway_refund": {
            "gateway": "WXPAY",
            "id": "refund-1",
            "status": "SUCCESS",
            "order_no": "order-1",
            "refund_no": "request-1",
            "amount": 8.5,
            "currency": "cny",
            "processed_at": "2026-08-27T12:00:00Z",
            "payload": {
                "authorization": "Bearer payment-secret",
                "url": "https://internal.example/refund?token=secret",
                "payer": {"openid": "openid-secret"},
                "credential": "gateway-credential"
            },
            "message": "upstream secret message"
        }
    });

    let projection = admin_wallet_payout_proof_projection(Some(&proof))
        .expect("object payout proof should be projected");
    assert_eq!(projection["channel"], "manual");
    assert_eq!(projection["gateway_refund"]["gateway"], "wxpay");
    assert_eq!(projection["gateway_refund"]["status"], "success");
    assert_eq!(
        projection["gateway_refund"]
            .as_object()
            .expect("gateway proof should be an object")
            .len(),
        8
    );
    let encoded = projection.to_string();
    for sensitive in [
        "payment-secret",
        "?token=secret",
        "openid-secret",
        "gateway-credential",
        "upstream secret message",
        "payload",
        "authorization",
        "payer",
        "openid",
        "credential",
        "message",
    ] {
        assert!(!encoded.contains(sensitive));
    }
}

#[test]
fn admin_refund_proof_projection_drops_mistyped_gateway_fields() {
    let proof = json!({
        "operator": "finance",
        "gateway_refund": {
            "gateway": {"credential": "secret"},
            "id": ["refund-1"],
            "status": "unknown-secret-status",
            "order_no": "https://example.test/?token=secret",
            "refund_no": 123,
            "amount": "8.5",
            "currency": "CNY?token=secret",
            "processed_at": "Bearer secret"
        }
    });

    let projection = admin_wallet_payout_proof_projection(Some(&proof))
        .expect("manual payout proof should remain available");
    assert_eq!(projection, json!({"operator": "finance"}));
    assert!(!projection.to_string().contains("secret"));
}
