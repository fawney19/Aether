use super::super::prepare_wallet_gateway_response_for_storage;
use super::{
    billing_order_no, billing_order_no_with_nonce, compute_plan_payment_amounts,
    normalize_checkout_request, plan_purchase_order_matches_checkout,
    prepare_billing_gateway_response_for_storage, wallet_payment_instructions_from_stored,
    AppState, BillingPlanCheckoutRequest,
};
use aether_data_contracts::repository::{
    billing::BillingPlanRecord, wallet::StoredAdminPaymentOrder,
};
use chrono::Utc;
use serde_json::json;

fn request(
    payment_method: Option<&str>,
    payment_provider: Option<&str>,
    payment_channel: Option<&str>,
) -> BillingPlanCheckoutRequest {
    BillingPlanCheckoutRequest {
        payment_method: payment_method.map(str::to_string),
        payment_provider: payment_provider.map(str::to_string),
        payment_channel: payment_channel.map(str::to_string),
    }
}

#[test]
fn checkout_normalization_preserves_canonical_and_legacy_epay_requests() {
    let canonical = normalize_checkout_request(request(Some("EPAY"), Some("epay"), Some("Alipay")))
        .expect("canonical EPay request should normalize");
    assert_eq!(canonical.payment_method, "epay");
    assert_eq!(canonical.payment_provider, "epay");
    assert_eq!(canonical.payment_channel.as_deref(), Some("alipay"));

    let legacy = normalize_checkout_request(request(Some("alipay"), Some("epay"), None))
        .expect("legacy EPay shorthand should normalize");
    // EPay is the durable payment namespace; the legacy method selects
    // only the aggregator channel.
    assert_eq!(legacy.payment_method, "epay");
    assert_eq!(legacy.payment_provider, "epay");
    assert_eq!(legacy.payment_channel.as_deref(), Some("alipay"));

    let defaulted = normalize_checkout_request(request(None, None, None))
        .expect("empty checkout request should use the EPay default");
    assert_eq!(defaulted.payment_method, "epay");
    assert_eq!(defaulted.payment_provider, "epay");
    assert!(defaulted.payment_channel.is_none());
}

#[test]
fn checkout_normalization_rejects_provider_method_and_legacy_channel_conflicts() {
    assert!(normalize_checkout_request(request(Some("alipay"), Some("stripe"), None)).is_err());
    assert!(normalize_checkout_request(request(Some("stripe"), Some("epay"), None)).is_err());
    assert!(
        normalize_checkout_request(request(Some("alipay"), Some("epay"), Some("wxpay"))).is_err()
    );
    assert!(normalize_checkout_request(request(Some("unknown"), Some("epay"), None)).is_err());
}

#[test]
fn checkout_normalization_leaves_direct_provider_channel_for_config_resolution() {
    let wxpay = normalize_checkout_request(request(Some("wxpay"), Some("wxpay"), None))
        .expect("wxpay checkout should normalize without a channel");
    assert_eq!(wxpay.payment_provider, "wxpay");
    assert_eq!(wxpay.payment_method, "wxpay");
    assert!(wxpay.payment_channel.is_none());

    let stripe = normalize_checkout_request(request(Some("stripe"), Some("stripe"), None))
        .expect("stripe checkout should normalize without a channel");
    assert_eq!(stripe.payment_provider, "stripe");
    assert_eq!(stripe.payment_method, "stripe");
    assert!(stripe.payment_channel.is_none());

    let explicit = normalize_checkout_request(request(Some("wxpay"), Some("wxpay"), Some("h5")))
        .expect("an explicit direct channel should be preserved");
    assert_eq!(explicit.payment_channel.as_deref(), Some("h5"));
}

#[test]
fn checkout_normalization_rejects_overlong_fields_instead_of_falling_back() {
    let too_long = "x".repeat(31);
    assert!(normalize_checkout_request(request(None, Some(&too_long), None)).is_err());
    assert!(normalize_checkout_request(request(Some(&too_long), None, None)).is_err());
    assert!(normalize_checkout_request(request(None, None, Some(&too_long))).is_err());
}

fn test_plan(price_amount: f64, price_currency: &str) -> BillingPlanRecord {
    BillingPlanRecord {
        id: "plan-test".to_string(),
        title: "Test".to_string(),
        description: None,
        price_amount,
        price_currency: price_currency.to_string(),
        duration_unit: "month".to_string(),
        duration_value: 1,
        enabled: true,
        sort_order: 0,
        max_active_per_user: 0,
        purchase_limit_scope: "none".to_string(),
        entitlements_json: json!({}),
        created_at_unix_secs: 0,
        updated_at_unix_secs: 0,
    }
}

#[test]
fn plan_payment_amounts_reject_non_finite_exchange_rate_and_results() {
    assert!(compute_plan_payment_amounts(&test_plan(10.0, "USD"), "CNY", f64::NAN).is_err());
    assert!(compute_plan_payment_amounts(&test_plan(f64::MAX, "USD"), "CNY", f64::MAX).is_err());
    assert!(
        compute_plan_payment_amounts(&test_plan(10.0, "USD"), "CNY", 7.25)
            .expect("valid plan amounts")
            .0
            .is_finite()
    );
}

#[test]
fn plan_payment_amounts_normalize_currency_at_the_public_boundary() {
    let amounts = compute_plan_payment_amounts(&test_plan(10.0, " USD "), " cny ", 7.25)
        .expect("trimmed ASCII currencies should be accepted");
    assert_eq!(amounts.0, 10.0);
    assert_eq!(amounts.1, 72.5);
    assert!(compute_plan_payment_amounts(&test_plan(10.0, "US$"), "CNY", 7.25).is_err());
    assert!(compute_plan_payment_amounts(&test_plan(10.0, "美元"), "CNY", 7.25).is_err());
    assert!(compute_plan_payment_amounts(&test_plan(10.0, "USD"), "CN", 7.25).is_err());
}

#[test]
fn usd_plan_paid_in_usd_ignores_non_usd_exchange_rate() {
    let amounts = compute_plan_payment_amounts(&test_plan(10.0, "USD"), "USD", 7.2)
        .expect("USD/USD plan checkout should be valid");
    assert_eq!(amounts, (10.0, 10.0));
}

fn pending_order(
    payment_method: &str,
    gateway_response: serde_json::Value,
) -> StoredAdminPaymentOrder {
    let now = Utc::now().timestamp().max(0) as u64;
    StoredAdminPaymentOrder {
        id: "order-test".to_string(),
        order_no: "pp-test".to_string(),
        wallet_id: "wallet-test".to_string(),
        user_id: Some("user-test".to_string()),
        amount_usd: 10.0,
        pay_amount: Some(72.5),
        pay_currency: Some("CNY".to_string()),
        exchange_rate: Some(7.25),
        refunded_amount_usd: 0.0,
        refundable_amount_usd: 0.0,
        payment_method: payment_method.to_string(),
        payment_provider: Some(
            gateway_response
                .get("gateway")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(payment_method)
                .to_string(),
        ),
        order_kind: "plan_purchase".to_string(),
        gateway_order_id: Some("gateway-test".to_string()),
        gateway_response: Some(gateway_response),
        status: "pending".to_string(),
        created_at_unix_ms: now.saturating_mul(1000),
        paid_at_unix_secs: None,
        credited_at_unix_secs: None,
        expires_at_unix_secs: Some(now.saturating_add(600)),
    }
}

#[tokio::test]
async fn plan_stripe_client_secret_cannot_be_copied_to_another_order_or_wallet_kind() {
    let state = AppState::new().expect("test app state");
    let client_secret = "pi_plan_source_secret_capability";
    let stored = prepare_billing_gateway_response_for_storage(
        &state,
        "stripe",
        "pp-source",
        "user-source",
        &json!({
            "gateway": "stripe",
            "client_secret": client_secret,
            "publishable_key": "pk_test_public",
        }),
    )
    .expect("source plan checkout should encrypt");
    let mut source = pending_order("stripe", stored);
    source.id = "plan-order-source".to_string();
    source.order_no = "pp-source".to_string();
    source.user_id = Some("user-source".to_string());
    assert_eq!(
        wallet_payment_instructions_from_stored(&state, &source).await["client_secret"],
        client_secret
    );

    let mut foreign = source.clone();
    foreign.id = "plan-order-foreign".to_string();
    foreign.order_no = "pp-foreign".to_string();
    assert!(wallet_payment_instructions_from_stored(&state, &foreign)
        .await
        .get("client_secret")
        .is_none());

    let wallet_ciphertext = prepare_wallet_gateway_response_for_storage(
        &state,
        "stripe",
        "po-wallet-source",
        "user-source",
        &json!({
            "gateway": "stripe",
            "client_secret": "pi_wallet_source_secret_capability",
            "publishable_key": "pk_test_public",
        }),
    )
    .expect("wallet checkout should encrypt");
    let mut plan_with_wallet_ciphertext = pending_order("stripe", wallet_ciphertext);
    plan_with_wallet_ciphertext.id = "plan-with-wallet-ciphertext".to_string();
    plan_with_wallet_ciphertext.order_no = "po-wallet-source".to_string();
    plan_with_wallet_ciphertext.user_id = Some("user-source".to_string());
    assert!(
        wallet_payment_instructions_from_stored(&state, &plan_with_wallet_ciphertext)
            .await
            .get("client_secret")
            .is_none()
    );
}

#[test]
fn pending_plan_reuse_requires_the_complete_payment_identity() {
    let order = pending_order(
        "stripe",
        json!({
            "gateway": "stripe",
            "payment_channel": "card",
            "product_id": "plan-test"
        }),
    );
    let matches = |order: &StoredAdminPaymentOrder| {
        plan_purchase_order_matches_checkout(
            order,
            "plan-test",
            "stripe",
            "stripe",
            "card",
            10.0,
            72.5,
            "CNY",
            7.25,
        )
    };
    assert!(matches(&order));

    let mut changed = order.clone();
    changed.payment_method = "alipay".to_string();
    assert!(!matches(&changed));
    let mut changed = order.clone();
    changed.gateway_response = Some(json!({
        "gateway": "wxpay",
        "payment_channel": "native",
        "product_id": "plan-test"
    }));
    assert!(!matches(&changed));
    let mut changed = order.clone();
    changed.gateway_response = Some(json!({
        "gateway": "stripe",
        "payment_channel": "link",
        "product_id": "plan-test"
    }));
    assert!(!matches(&changed));
    let mut changed = order.clone();
    changed.pay_amount = Some(72.0);
    assert!(!matches(&changed));
    let mut changed = order.clone();
    changed.pay_currency = Some("USD".to_string());
    assert!(!matches(&changed));
    let mut changed = order;
    changed.exchange_rate = Some(7.0);
    assert!(!matches(&changed));
}

#[test]
fn pending_plan_reuse_accepts_legacy_epay_method_only_for_same_channel() {
    let order = pending_order(
        "alipay",
        json!({
            "gateway": "epay",
            "payment_channel": "alipay",
            "product_id": "plan-test"
        }),
    );
    assert!(plan_purchase_order_matches_checkout(
        &order,
        "plan-test",
        "epay",
        "epay",
        "alipay",
        10.0,
        72.5,
        "CNY",
        7.25,
    ));
    assert!(!plan_purchase_order_matches_checkout(
        &order,
        "plan-test",
        "epay",
        "epay",
        "wxpay",
        10.0,
        72.5,
        "CNY",
        7.25,
    ));
}

#[test]
fn billing_order_number_is_stable_for_retries_and_changes_with_payment_identity() {
    let now = Utc::now();
    let first = billing_order_no(
        "user-test",
        "plan-test",
        "stripe",
        "stripe",
        "card",
        10.0,
        72.5,
        "CNY",
        7.25,
        now,
    );
    let retry = billing_order_no(
        "user-test",
        "plan-test",
        "stripe",
        "stripe",
        "card",
        10.0,
        72.5,
        "CNY",
        7.25,
        now,
    );
    assert_eq!(first, retry);
    assert!(first.starts_with("pp_"));
    assert!(first.len() <= 64);
    let different_channel = billing_order_no(
        "user-test",
        "plan-test",
        "stripe",
        "stripe",
        "link",
        10.0,
        72.5,
        "CNY",
        7.25,
        now,
    );
    assert_ne!(first, different_channel);
}

#[test]
fn cancelled_stripe_retry_uses_a_new_merchant_order_identity() {
    let now = Utc::now();
    let original = billing_order_no(
        "user-test",
        "plan-test",
        "stripe",
        "stripe",
        "card",
        10.0,
        72.5,
        "CNY",
        7.25,
        now,
    );
    let recovered = billing_order_no_with_nonce(
        "user-test",
        "plan-test",
        "stripe",
        "stripe",
        "card",
        10.0,
        72.5,
        "CNY",
        7.25,
        "stripe-cancelled-recovery",
        now,
    );
    assert_ne!(original, recovered);
    assert!(recovered.starts_with("pp_"));
    assert!(recovered.len() <= 64);
}

#[test]
fn direct_channel_resolution_uses_the_configured_allowlist() {
    let record = aether_data_contracts::repository::billing::PaymentGatewayConfigRecord {
        provider: "wxpay".to_string(),
        enabled: true,
        endpoint_url: "https://pay.example.test".to_string(),
        callback_base_url: Some("https://app.example.test".to_string()),
        merchant_id: "merchant".to_string(),
        merchant_key_encrypted: Some("encrypted".to_string()),
        pay_currency: "CNY".to_string(),
        usd_exchange_rate: 7.0,
        min_recharge_usd: 1.0,
        channels_json: json!([
            {"channel": "native", "display_name": "Native", "fee_rate": 0.0}
        ]),
        created_at_unix_secs: 0,
        updated_at_unix_secs: 0,
    };
    let selected = super::resolve_direct_gateway_channel("wxpay", &record, None)
        .expect("configured native channel should be selected");
    assert_eq!(selected.channel, "native");
    assert!(super::resolve_direct_gateway_channel("wxpay", &record, Some("h5")).is_err());
}
