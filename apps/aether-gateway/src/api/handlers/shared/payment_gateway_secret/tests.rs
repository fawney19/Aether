use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;

use super::{
    open_payment_gateway_secret, seal_payment_gateway_secret, PaymentGatewaySecretBinding,
    PAYMENT_GATEWAY_SECRET_ENVELOPE_V2, PAYMENT_GATEWAY_SECRET_ENVELOPE_V3, STRIPE_DEFAULT_API_URL,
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

#[test]
fn v3_round_trip_binds_destination_and_rejects_tampering() {
    let state = state_with_encryption_key();
    let binding = PaymentGatewaySecretBinding::new(
        " EPay ",
        "https://payments.example.test:443/checkout/",
        " merchant-1 ",
    )
    .expect("payment gateway binding should build");
    let sealed = seal_payment_gateway_secret(&state, &binding, "secret-value")
        .expect("payment gateway secret should seal");

    let opened = open_payment_gateway_secret(&state, &binding, &sealed)
        .expect("payment gateway secret should open");
    assert_eq!(opened.plaintext, "secret-value");
    assert!(!opened.migration_required);
    assert!(open_payment_gateway_secret(
        &state,
        &PaymentGatewaySecretBinding::new(
            "epay",
            "https://payments.example.test/other",
            "merchant-1",
        )
        .unwrap(),
        &sealed,
    )
    .is_err());
    assert!(open_payment_gateway_secret(
        &state,
        &PaymentGatewaySecretBinding::new(
            "epay",
            "https://payments.example.test/checkout/",
            "merchant-2",
        )
        .unwrap(),
        &sealed,
    )
    .is_err());
    assert!(open_payment_gateway_secret(
        &state,
        &PaymentGatewaySecretBinding::new(
            "alipay",
            "https://payments.example.test/checkout/",
            "merchant-1",
        )
        .unwrap(),
        &sealed,
    )
    .is_err());

    let stripped = sealed
        .strip_prefix(PAYMENT_GATEWAY_SECRET_ENVELOPE_V3)
        .and_then(|value| value.strip_prefix("aether-runtime-secret-v1:"))
        .expect("test value should contain both envelope layers");
    assert!(open_payment_gateway_secret(&state, &binding, stripped).is_err());

    let mut tampered = sealed.into_bytes();
    let last = tampered
        .last_mut()
        .expect("sealed value should not be empty");
    *last = if *last == b'A' { b'B' } else { b'A' };
    let tampered = String::from_utf8(tampered).expect("ciphertext should remain utf-8");
    assert!(open_payment_gateway_secret(&state, &binding, &tampered).is_err());
}

#[test]
fn authenticated_legacy_values_migrate_to_v3_destination_binding() {
    let state = state_with_encryption_key();
    let binding = PaymentGatewaySecretBinding::new(
        "epay",
        "https://pay.example.test/submit.php",
        "merchant-1",
    )
    .unwrap();
    let legacy = encrypt_catalog_secret_with_fallbacks(&state, "legacy-secret")
        .expect("legacy secret should encrypt");
    let opened = open_payment_gateway_secret(&state, &binding, &legacy)
        .expect("legacy secret should migrate");
    assert_eq!(opened.plaintext, "legacy-secret");
    assert!(opened.migration_required);
    assert!(opened
        .protected
        .starts_with("aether-payment-gateway-secret-v3:"));

    let old_v2 = seal_runtime_secret_payload(
        &state,
        "payment-gateway-secret-bound-v2\0provider-bytes=4\0epay\0field=merchant-key",
        "v2-secret",
    )
    .expect("legacy v2 secret should encrypt");
    let old_v2 = format!("{PAYMENT_GATEWAY_SECRET_ENVELOPE_V2}{old_v2}");
    let migrated = open_payment_gateway_secret(&state, &binding, &old_v2)
        .expect("legacy v2 secret should migrate");
    assert_eq!(migrated.plaintext, "v2-secret");
    assert!(migrated.migration_required);
    assert!(migrated
        .protected
        .starts_with(PAYMENT_GATEWAY_SECRET_ENVELOPE_V3));

    assert!(open_payment_gateway_secret(
        &state,
        &binding,
        "aether-payment-gateway-secret-v4:unknown",
    )
    .is_err());
    assert!(open_payment_gateway_secret(&state, &binding, "plaintext-secret").is_err());

    let other_runtime = seal_runtime_secret_payload(&state, "another-purpose", "secret")
        .expect("runtime secret should seal");
    assert!(open_payment_gateway_secret(&state, &binding, &other_runtime).is_err());
}

#[test]
fn canonical_binding_uses_provider_defaults_and_rejects_unsafe_urls() {
    let default_alipay = PaymentGatewaySecretBinding::new("ALIPAY", "", "merchant")
        .expect("default Alipay endpoint should be accepted");
    let explicit_alipay = PaymentGatewaySecretBinding::new(
        "alipay",
        "https://OPENAPI.ALIPAY.COM:443/gateway.do",
        "merchant",
    )
    .expect("explicit Alipay endpoint should be accepted");
    assert_eq!(default_alipay.endpoint_url, explicit_alipay.endpoint_url);
    let default_stripe = PaymentGatewaySecretBinding::new("stripe", "", "merchant")
        .expect("default Stripe endpoint should be accepted");
    let explicit_stripe =
        PaymentGatewaySecretBinding::new("stripe", "https://API.STRIPE.COM:443/", "merchant")
            .expect("official Stripe endpoint should be accepted");
    assert_eq!(default_stripe.endpoint_url, STRIPE_DEFAULT_API_URL);
    assert_eq!(default_stripe, explicit_stripe);
    assert!(PaymentGatewaySecretBinding::new(
        "stripe",
        "https://stripe-proxy.example.test",
        "merchant",
    )
    .is_err());
    for endpoint in [
        "http://payments.example.test",
        "https://user:password@payments.example.test",
        "https://127.0.0.1/pay",
        "https://payments.example.test/#fragment",
    ] {
        assert!(
            PaymentGatewaySecretBinding::new("stripe", endpoint, "merchant").is_err(),
            "unsafe endpoint should be rejected: {endpoint}"
        );
    }
}
