use super::*;
#[test]
fn referral_refund_confirmation_rejects_forged_expired_reused_and_changed_risk() {
    let state = crate::AppState::new()
        .expect("state")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::disabled()
                .with_encryption_key_for_tests(aether_crypto::DEVELOPMENT_ENCRYPTION_KEY),
        );
    let purpose = confirmation_purpose("wallet", "refund", "complete", "admin");
    let risk = json!({"total_shortfall_usd":3.0,"total_deductible_usd":2.0,"rewards":[{"inviter_user_id":"inviter","available_gift_usd":2.0}]});
    let token = seal_runtime_secret_payload(
        &state,
        &purpose,
        &json!({"expires_at":1300,"risk":risk}).to_string(),
    )
    .expect("token");
    assert!(confirmation_matches(
        &state,
        &purpose,
        Some(&token),
        &risk,
        1000
    ));
    assert!(!confirmation_matches(
        &state,
        &purpose,
        Some("forged"),
        &risk,
        1000
    ));
    assert!(!confirmation_matches(
        &state,
        &purpose,
        Some(&token),
        &risk,
        1300
    ));
    assert!(!confirmation_matches(
        &state,
        &confirmation_purpose("wallet", "refund", "process", "admin"),
        Some(&token),
        &risk,
        1000
    ));
    assert!(!confirmation_matches(
        &state,
        &confirmation_purpose("wallet", "refund", "complete", "other-admin"),
        Some(&token),
        &risk,
        1000
    ));
    let changed = json!({"total_shortfall_usd":4.0,"total_deductible_usd":1.0,"rewards":[{"inviter_user_id":"inviter","available_gift_usd":1.0}]});
    assert!(!confirmation_matches(
        &state,
        &purpose,
        Some(&token),
        &changed,
        1000
    ));
}
