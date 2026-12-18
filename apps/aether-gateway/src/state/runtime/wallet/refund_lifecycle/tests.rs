use super::*;
use serde_json::json;

fn refund_with_proof(proof: serde_json::Value) -> AdminWalletRefundRecord {
    AdminWalletRefundRecord {
        id: "refund-proof-lifecycle".to_string(),
        refund_no: "rf-proof-lifecycle".to_string(),
        wallet_id: "wallet-proof-lifecycle".to_string(),
        user_id: Some("user-proof-lifecycle".to_string()),
        payment_order_id: None,
        source_type: "manual".to_string(),
        source_id: None,
        refund_mode: "original_channel".to_string(),
        amount_usd: 4.0,
        status: "processing".to_string(),
        reason: Some("proof lifecycle regression".to_string()),
        failure_reason: None,
        gateway_refund_id: Some("gateway-proof-lifecycle".to_string()),
        payout_method: Some("wxpay".to_string()),
        payout_reference: None,
        payout_proof: Some(proof),
        requested_by: Some("user-proof-lifecycle".to_string()),
        approved_by: Some("admin-proof-lifecycle".to_string()),
        processed_by: Some("admin-proof-lifecycle".to_string()),
        created_at_unix_ms: 1_710_000_000,
        updated_at_unix_secs: 1_710_000_000,
        processed_at_unix_secs: Some(1_710_000_010),
        completed_at_unix_secs: None,
    }
}

#[tokio::test]
async fn completion_preserves_processing_proof_on_non_terminal_retry() {
    let processing_proof = json!({
        "gateway": "wxpay",
        "id": "gateway-proof-lifecycle",
        "status": "processing"
    });
    let state = AppState::new()
        .expect("gateway state should build")
        .with_admin_wallet_refunds_for_tests([refund_with_proof(processing_proof.clone())]);

    let outcome = state
        .admin_complete_wallet_refund(
            "wallet-proof-lifecycle",
            "refund-proof-lifecycle",
            Some("gateway-proof-lifecycle"),
            None,
            Some(json!({
                "gateway": "wxpay",
                "id": "gateway-proof-lifecycle",
                "status": "pending",
                "attempt": 2
            })),
        )
        .await
        .expect("completion should resolve");
    let AdminWalletMutationOutcome::Applied(refund) = outcome else {
        panic!("completion should apply");
    };
    assert_eq!(refund.status, "succeeded");
    assert_eq!(refund.payout_proof, Some(processing_proof));
}

#[tokio::test]
async fn completion_allows_terminal_success_proof_to_upgrade_processing_evidence() {
    let state = AppState::new()
        .expect("gateway state should build")
        .with_admin_wallet_refunds_for_tests([refund_with_proof(json!({
            "gateway": "wxpay",
            "id": "gateway-proof-lifecycle",
            "status": "processing"
        }))]);
    let success_proof = json!({
        "gateway": "wxpay",
        "id": "gateway-proof-lifecycle",
        "status": "succeeded",
        "processed_at": "2026-08-29T00:00:00Z"
    });

    let outcome = state
        .admin_complete_wallet_refund(
            "wallet-proof-lifecycle",
            "refund-proof-lifecycle",
            Some("gateway-proof-lifecycle"),
            None,
            Some(success_proof.clone()),
        )
        .await
        .expect("completion should resolve");
    let AdminWalletMutationOutcome::Applied(refund) = outcome else {
        panic!("completion should apply");
    };
    assert_eq!(refund.status, "succeeded");
    assert_eq!(refund.payout_proof, Some(success_proof));
}
