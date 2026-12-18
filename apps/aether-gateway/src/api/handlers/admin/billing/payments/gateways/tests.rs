use aether_crypto::{encrypt_python_fernet_plaintext, DEVELOPMENT_ENCRYPTION_KEY};
use aether_data_contracts::repository::billing::PaymentGatewayConfigRecord;
use serde_json::{json, Value};

use super::{
    legacy_secret_reuse_requires_reentry, merge_gateway_secret_maps,
    resolve_admin_payment_gateway_provider,
};
use crate::api::handlers::shared::PaymentGatewaySecretBinding;

fn gateway_record(
    endpoint_url: &str,
    merchant_id: &str,
    merchant_key_encrypted: Option<String>,
) -> PaymentGatewayConfigRecord {
    PaymentGatewayConfigRecord {
        provider: "stripe".to_string(),
        enabled: true,
        endpoint_url: endpoint_url.to_string(),
        callback_base_url: None,
        merchant_id: merchant_id.to_string(),
        merchant_key_encrypted,
        pay_currency: "USD".to_string(),
        usd_exchange_rate: 1.0,
        min_recharge_usd: 1.0,
        channels_json: json!({}),
        created_at_unix_secs: 1,
        updated_at_unix_secs: 1,
    }
}

#[test]
fn legacy_secret_reuse_requires_reentry_after_binding_change() {
    let legacy = encrypt_python_fernet_plaintext(DEVELOPMENT_ENCRYPTION_KEY, "legacy-secret")
        .expect("legacy secret should encrypt");
    let old_record = gateway_record("https://api.stripe.com", "merchant-old", Some(legacy));
    let changed_binding =
        PaymentGatewaySecretBinding::new("stripe", "https://api.stripe.com", "merchant-new")
            .expect("changed binding should be valid");
    assert!(legacy_secret_reuse_requires_reentry(
        Some(&old_record),
        &changed_binding,
    ));

    let v2_record = gateway_record(
        "https://api.stripe.com",
        "merchant-old",
        Some("aether-payment-gateway-secret-v2:legacy".to_string()),
    );
    assert!(legacy_secret_reuse_requires_reentry(
        Some(&v2_record),
        &changed_binding,
    ));
}

#[test]
fn legacy_secret_reuse_is_allowed_only_for_same_binding_or_bound_v3() {
    let legacy = encrypt_python_fernet_plaintext(DEVELOPMENT_ENCRYPTION_KEY, "legacy-secret")
        .expect("legacy secret should encrypt");
    let old_record = gateway_record("https://API.STRIPE.COM:443/", "merchant-old", Some(legacy));
    let same_binding =
        PaymentGatewaySecretBinding::new("stripe", "https://api.stripe.com:443/", " merchant-old ")
            .expect("same binding should be valid");
    assert!(!legacy_secret_reuse_requires_reentry(
        Some(&old_record),
        &same_binding,
    ));

    let v3_record = gateway_record(
        "https://api.stripe.com",
        "merchant-old",
        Some("aether-payment-gateway-secret-v3:bound".to_string()),
    );
    let changed_binding =
        PaymentGatewaySecretBinding::new("stripe", "https://api.stripe.com", "merchant-new")
            .expect("changed binding should be valid");
    assert!(!legacy_secret_reuse_requires_reentry(
        Some(&v3_record),
        &changed_binding,
    ));
}

#[test]
fn stripe_secret_rotation_preserves_omitted_secret_fields() {
    let existing = json!({
        "secret_key": "old-secret-key",
        "webhook_secret": "old-webhook"
    })
    .to_string();
    let updates = json!({"webhook_secret": "new-webhook"})
        .as_object()
        .cloned()
        .expect("updates should be an object");

    let merged = Value::Object(
        merge_gateway_secret_maps(Some(&existing), updates)
            .expect("valid secret maps should merge"),
    );
    assert_eq!(merged["secret_key"], "old-secret-key");
    assert_eq!(merged["webhook_secret"], "new-webhook");
}

#[test]
fn wxpay_secret_rotation_preserves_omitted_secret_fields() {
    let existing = json!({
        "private_key": "old-private",
        "api_v3_key": "old-api-v3-key",
        "public_key": "old-public"
    })
    .to_string();
    let updates = json!({"api_v3_key": "new-api-v3-key"})
        .as_object()
        .cloned()
        .expect("updates should be an object");

    let merged = Value::Object(
        merge_gateway_secret_maps(Some(&existing), updates)
            .expect("valid secret maps should merge"),
    );
    assert_eq!(merged["private_key"], "old-private");
    assert_eq!(merged["api_v3_key"], "new-api-v3-key");
    assert_eq!(merged["public_key"], "old-public");
}

#[test]
fn generic_gateway_routes_never_fall_back_to_epay() {
    assert_eq!(
        resolve_admin_payment_gateway_provider(
            "/api/admin/payments/gateways/stripe",
            "update_payment_gateway",
        )
        .as_deref(),
        Some("stripe")
    );
    assert!(resolve_admin_payment_gateway_provider(
        "/api/admin/payments/gateways/unsupported",
        "update_payment_gateway",
    )
    .is_none());
    assert!(resolve_admin_payment_gateway_provider(
        "/api/admin/payments/gateways/stripe/extra",
        "get_payment_gateway",
    )
    .is_none());
    assert_eq!(
        resolve_admin_payment_gateway_provider("/api/admin/payments/epay", "update_epay_gateway",)
            .as_deref(),
        Some("epay")
    );
}
