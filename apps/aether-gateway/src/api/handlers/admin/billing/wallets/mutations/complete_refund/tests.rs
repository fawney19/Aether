use super::{gateway_refund_mode_allowed, is_safe_gateway_refund_id, merge_gateway_refund_proof};
use crate::api::handlers::shared::DirectGatewayRefundResult;
use serde_json::json;

#[test]
fn gateway_refund_merge_replaces_legacy_raw_payload() {
    let existing = json!({
        "channel": "manual",
        "gateway_refund": {
            "payload": {
                "authorization": "Bearer legacy-secret",
                "payer": {"openid": "openid-secret"}
            }
        }
    });
    let result = DirectGatewayRefundResult {
        gateway_refund_id: "refund-1".to_string(),
        status: "success".to_string(),
        proof: json!({
            "gateway": "wxpay",
            "id": "refund-1",
            "status": "success",
            "order_no": "order-1",
            "refund_no": "request-1",
            "amount": 8.5,
            "currency": "CNY",
            "processed_at": "2026-08-27T12:00:00Z"
        }),
    };

    let merged = merge_gateway_refund_proof(Some(existing), Some(&result))
        .expect("gateway proof should be merged");
    assert_eq!(merged["channel"], "manual");
    assert_eq!(merged["gateway_refund"], result.proof);
    let encoded = merged.to_string();
    assert!(!encoded.contains("legacy-secret"));
    assert!(!encoded.contains("openid-secret"));
    assert!(!encoded.contains("payload"));
}

#[test]
fn manual_gateway_refund_ids_use_the_same_strict_identifier_policy() {
    assert!(is_safe_gateway_refund_id("refund_123-ABC"));
    for value in [
        "Authorization: Bearer secret",
        "https://internal.example/refund?token=secret",
        "refund id",
        "payer/openid",
    ] {
        assert!(!is_safe_gateway_refund_id(value));
    }
    assert!(!is_safe_gateway_refund_id(&"a".repeat(129)));
}

#[test]
fn gateway_refunds_are_limited_to_original_channel_mode() {
    assert!(gateway_refund_mode_allowed("original_channel"));
    assert!(gateway_refund_mode_allowed(" Original_Channel "));
    assert!(!gateway_refund_mode_allowed("offline_payout"));
    assert!(!gateway_refund_mode_allowed(""));
}
