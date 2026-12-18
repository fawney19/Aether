use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;

use super::{
    open_payment_order_stripe_client_secret, seal_payment_order_stripe_client_secret,
    PaymentOrderStripeSecretBinding,
};
use crate::api::handlers::shared::{
    encrypt_catalog_secret_with_fallbacks, seal_runtime_secret_payload,
};
use crate::{data::GatewayDataState, AppState};

fn state_with_encryption_key() -> AppState {
    AppState::new()
        .expect("test state should build")
        .with_data_state_for_tests(
            GatewayDataState::disabled().with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        )
}

fn binding(order_no: &str, user_id: &str, order_kind: &str) -> PaymentOrderStripeSecretBinding {
    PaymentOrderStripeSecretBinding::new(order_no, Some(user_id), order_kind, "stripe")
        .expect("test binding should be valid")
}

#[test]
fn v2_ciphertext_is_bound_to_order_owner_kind_provider_and_field() {
    let state = state_with_encryption_key();
    let source = binding("po-source", "user-a", "wallet_recharge");
    let sealed =
        seal_payment_order_stripe_client_secret(&state, &source, "pi_source_secret_capability")
            .expect("client secret should seal");

    let opened = open_payment_order_stripe_client_secret(&state, &source, &sealed)
        .expect("matching order should open");
    assert_eq!(opened.plaintext, "pi_source_secret_capability");
    assert!(!opened.migration_required);
    for foreign in [
        binding("po-foreign", "user-a", "wallet_recharge"),
        binding("po-source", "user-b", "wallet_recharge"),
        binding("po-source", "user-a", "plan_purchase"),
    ] {
        assert!(open_payment_order_stripe_client_secret(&state, &foreign, &sealed).is_err());
    }
    assert!(PaymentOrderStripeSecretBinding::new(
        "po-source",
        Some("user-a"),
        "wallet_recharge",
        "alipay",
    )
    .is_err());
}

#[test]
fn reader_migrates_only_real_legacy_fernet_and_rejects_other_envelopes() {
    let state = state_with_encryption_key();
    let binding = binding("po-source", "user-a", "wallet_recharge");
    let legacy = encrypt_catalog_secret_with_fallbacks(&state, "pi_legacy_secret_capability")
        .expect("legacy secret should encrypt");
    let opened = open_payment_order_stripe_client_secret(&state, &binding, &legacy)
        .expect("real legacy Fernet should open");
    assert!(opened.migration_required);
    assert!(opened
        .protected
        .starts_with("aether-payment-order-stripe-client-secret-v2:"));

    for stored in [
        "plaintext-secret",
        "aether-payment-order-stripe-client-secret-v3:unknown",
        "aether-payment-gateway-secret-v2:foreign",
    ] {
        assert!(open_payment_order_stripe_client_secret(&state, &binding, stored).is_err());
    }
    let foreign_runtime = seal_runtime_secret_payload(&state, "another-purpose", "pi_x_secret_y")
        .expect("runtime secret should seal");
    assert!(open_payment_order_stripe_client_secret(&state, &binding, &foreign_runtime,).is_err());

    let invalid_legacy = encrypt_catalog_secret_with_fallbacks(&state, "not-a-stripe-secret")
        .expect("legacy value should encrypt");
    assert!(open_payment_order_stripe_client_secret(&state, &binding, &invalid_legacy,).is_err());
}
