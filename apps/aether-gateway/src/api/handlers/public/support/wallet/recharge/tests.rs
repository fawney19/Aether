use super::{
    attach_wallet_recharge_claim_token, prepare_wallet_gateway_response_for_storage,
    prepare_wallet_gateway_response_for_storage_with_encrypt, sanitize_wallet_gateway_response,
    stripe_wallet_checkout_response_is_canceled, stripe_wallet_idempotency_key,
    wallet_payment_instructions_from_checkout, wallet_payment_instructions_from_stored,
    wallet_payment_order_payload_from_record, wallet_recharge_order_is_settled,
    wallet_recharge_order_matches_effective_request, wallet_recharge_order_matches_request,
    wallet_recharge_payment_breakdown, wallet_recharge_replay_payment_instructions,
    wallet_test_recharge_payload_matches_request, wallet_test_recharge_replay_payment_instructions,
    AppState, NormalizedWalletCreateRechargeRequest, WalletRechargePaymentBreakdown,
    STRIPE_CLIENT_SECRET_ENCRYPTED_KEY, WALLET_RECHARGE_ORDER_KIND,
};
use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;
use aether_data_runtime::repository::auth::InMemoryAuthApiKeySnapshotRepository;
use aether_data_runtime::repository::wallet::{
    CreateWalletRechargeOrderInput, CreateWalletRechargeOrderOutcome, InMemoryWalletRepository,
    StoredAdminPaymentOrder, WalletReadRepository, WalletWriteRepository,
};
use chrono::Utc;
use serde_json::json;
use std::sync::Arc;

use crate::api::handlers::shared::encrypt_catalog_secret_with_fallbacks;
use crate::data::GatewayDataState;

fn stored_checkout_order(
    provider: &str,
    status: &str,
    expires_at_unix_secs: Option<u64>,
    gateway_response: serde_json::Value,
) -> StoredAdminPaymentOrder {
    StoredAdminPaymentOrder {
        id: "order-test".to_string(),
        order_no: "po-test".to_string(),
        wallet_id: "wallet-test".to_string(),
        user_id: Some("user-test".to_string()),
        amount_usd: 10.0,
        pay_amount: Some(10.0),
        pay_currency: Some("USD".to_string()),
        exchange_rate: Some(1.0),
        refunded_amount_usd: 0.0,
        refundable_amount_usd: 0.0,
        payment_method: provider.to_string(),
        payment_provider: Some(provider.to_string()),
        order_kind: super::WALLET_RECHARGE_ORDER_KIND.to_string(),
        gateway_order_id: Some("gateway-test".to_string()),
        gateway_response: Some(gateway_response),
        status: status.to_string(),
        created_at_unix_ms: 1,
        paid_at_unix_secs: None,
        credited_at_unix_secs: None,
        expires_at_unix_secs,
    }
}

#[test]
fn stripe_canceled_response_detection_is_case_and_whitespace_insensitive() {
    assert!(stripe_wallet_checkout_response_is_canceled(&json!({
        "status": " canceled "
    })));
    assert!(stripe_wallet_checkout_response_is_canceled(&json!({
        "status": "CANCELED"
    })));
    assert!(!stripe_wallet_checkout_response_is_canceled(&json!({
        "status": "requires_payment_method"
    })));
    assert!(!stripe_wallet_checkout_response_is_canceled(&json!({
        "status": null
    })));
    assert!(!stripe_wallet_checkout_response_is_canceled(&json!({
        "status": ["canceled"]
    })));
}

#[test]
fn stripe_wallet_retry_key_is_stable_distinct_and_keeps_order_identity() {
    let order_no = "po_202608291234567890123456789012345678";
    let initial = stripe_wallet_idempotency_key(order_no, false);
    let retry = stripe_wallet_idempotency_key(order_no, true);

    assert_ne!(initial, retry);
    assert_eq!(initial, stripe_wallet_idempotency_key(order_no, false));
    assert_eq!(retry, stripe_wallet_idempotency_key(order_no, true));
    assert!(initial.contains(order_no));
    assert!(retry.contains(order_no));
    assert!(initial.len() <= 255);
    assert!(retry.len() <= 255);
    assert!(retry.ends_with("-retry-1"));
}

#[tokio::test]
async fn stripe_client_secret_is_encrypted_at_rest_and_only_rehydrated_explicitly() {
    let state = AppState::new().expect("test app state");
    let client_secret = "pi_test_123_secret_payment_capability";
    let checkout = json!({
        "gateway": "stripe",
        "gateway_order_id": "pi_test_123",
        "intent_id": "pi_test_123",
        "client_secret": client_secret,
        "publishable_key": "pk_test_public",
        "payment_channel": "card",
    });

    let stored = prepare_wallet_gateway_response_for_storage(
        &state,
        "stripe",
        "po-test",
        "user-test",
        &checkout,
    )
    .expect("Stripe checkout should encrypt");
    assert!(stored.get("client_secret").is_none());
    assert!(stored
        .get(STRIPE_CLIENT_SECRET_ENCRYPTED_KEY)
        .and_then(serde_json::Value::as_str)
        .is_some());
    assert!(!stored.to_string().contains(client_secret));

    let projected = sanitize_wallet_gateway_response(Some(stored.clone()));
    assert!(projected.get("client_secret").is_none());
    assert!(projected.get(STRIPE_CLIENT_SECRET_ENCRYPTED_KEY).is_none());

    let fresh = wallet_payment_instructions_from_checkout("stripe", &checkout);
    assert_eq!(fresh["client_secret"], client_secret);
    let order = stored_checkout_order("stripe", "pending", Some(u64::MAX), stored);
    let resumed = wallet_payment_instructions_from_stored(&state, &order).await;
    assert_eq!(resumed["client_secret"], client_secret);
}

#[tokio::test]
async fn wallet_stripe_client_secret_cannot_be_copied_to_another_order_or_kind() {
    let state = AppState::new().expect("test app state");
    let client_secret = "pi_wallet_source_secret_capability";
    let stored = prepare_wallet_gateway_response_for_storage(
        &state,
        "stripe",
        "po-source",
        "user-source",
        &json!({
            "gateway": "stripe",
            "client_secret": client_secret,
            "publishable_key": "pk_test_public",
        }),
    )
    .expect("source checkout should encrypt");
    let mut source = stored_checkout_order("stripe", "pending", Some(u64::MAX), stored.clone());
    source.id = "order-source".to_string();
    source.order_no = "po-source".to_string();
    source.user_id = Some("user-source".to_string());
    assert_eq!(
        wallet_payment_instructions_from_stored(&state, &source).await["client_secret"],
        client_secret
    );

    let mut foreign_order = source.clone();
    foreign_order.id = "order-foreign".to_string();
    foreign_order.order_no = "po-foreign".to_string();
    assert!(
        wallet_payment_instructions_from_stored(&state, &foreign_order)
            .await
            .get("client_secret")
            .is_none()
    );

    let mut foreign_owner = source.clone();
    foreign_owner.id = "order-foreign-owner".to_string();
    foreign_owner.user_id = Some("user-foreign".to_string());
    assert!(
        wallet_payment_instructions_from_stored(&state, &foreign_owner)
            .await
            .get("client_secret")
            .is_none()
    );

    let mut foreign_kind = source;
    foreign_kind.id = "order-plan".to_string();
    foreign_kind.order_kind = "plan_purchase".to_string();
    assert!(
        wallet_payment_instructions_from_stored(&state, &foreign_kind)
            .await
            .get("client_secret")
            .is_none()
    );
}

#[tokio::test]
async fn legacy_wallet_stripe_secret_is_atomically_migrated_but_unknown_envelope_is_not() {
    let wallet_repository = Arc::new(InMemoryWalletRepository::default());
    let auth_repository = Arc::new(InMemoryAuthApiKeySnapshotRepository::default());
    let state = AppState::new()
        .expect("test app state")
        .with_data_state_for_tests(
            GatewayDataState::with_auth_and_wallet_for_tests(
                auth_repository,
                Arc::clone(&wallet_repository),
            )
            .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY),
        );
    let plaintext = "pi_legacy_wallet_secret_capability";
    let legacy = encrypt_catalog_secret_with_fallbacks(&state, plaintext)
        .expect("legacy Fernet should encrypt");
    let expires_at = Utc::now().timestamp().max(0) as u64 + 600;
    let order = match wallet_repository
        .create_wallet_recharge_order(CreateWalletRechargeOrderInput {
            preferred_wallet_id: Some("wallet-legacy".to_string()),
            user_id: "user-legacy".to_string(),
            amount_usd: 10.0,
            pay_amount: Some(10.0),
            pay_currency: Some("USD".to_string()),
            exchange_rate: Some(1.0),
            payment_method: "stripe".to_string(),
            payment_provider: Some("stripe".to_string()),
            payment_channel: Some("card".to_string()),
            gateway_order_id: "pi-legacy".to_string(),
            gateway_response: json!({
                "gateway": "stripe",
                "publishable_key": "pk_test_public",
                (STRIPE_CLIENT_SECRET_ENCRYPTED_KEY): legacy,
            }),
            order_no: "po-legacy".to_string(),
            expires_at_unix_secs: expires_at,
        })
        .await
        .expect("legacy order creation should run")
    {
        CreateWalletRechargeOrderOutcome::Created(order) => order,
        other => panic!("unexpected legacy order outcome: {other:?}"),
    };

    let instructions = wallet_payment_instructions_from_stored(&state, &order).await;
    assert_eq!(instructions["client_secret"], plaintext);
    let migrated = wallet_repository
        .find_admin_payment_order(&order.id)
        .await
        .expect("migrated order should be readable")
        .expect("migrated order should remain");
    assert!(migrated
        .gateway_response
        .as_ref()
        .and_then(|response| response[STRIPE_CLIENT_SECRET_ENCRYPTED_KEY].as_str())
        .is_some_and(|value| value.starts_with(
            "aether-payment-order-stripe-client-secret-v2:aether-runtime-secret-v1:"
        )));

    let unknown = "aether-payment-order-stripe-client-secret-v3:unknown";
    let unknown_order = match wallet_repository
        .create_wallet_recharge_order(CreateWalletRechargeOrderInput {
            preferred_wallet_id: Some("wallet-unknown".to_string()),
            user_id: "user-unknown".to_string(),
            amount_usd: 10.0,
            pay_amount: Some(10.0),
            pay_currency: Some("USD".to_string()),
            exchange_rate: Some(1.0),
            payment_method: "stripe".to_string(),
            payment_provider: Some("stripe".to_string()),
            payment_channel: Some("card".to_string()),
            gateway_order_id: "pi-unknown".to_string(),
            gateway_response: json!({
                "gateway": "stripe",
                "publishable_key": "pk_test_public",
                (STRIPE_CLIENT_SECRET_ENCRYPTED_KEY): unknown,
            }),
            order_no: "po-unknown".to_string(),
            expires_at_unix_secs: expires_at,
        })
        .await
        .expect("unknown-envelope order creation should run")
    {
        CreateWalletRechargeOrderOutcome::Created(order) => order,
        other => panic!("unexpected unknown-envelope outcome: {other:?}"),
    };
    assert!(
        wallet_payment_instructions_from_stored(&state, &unknown_order)
            .await
            .get("client_secret")
            .is_none()
    );
    let unchanged = wallet_repository
        .find_admin_payment_order(&unknown_order.id)
        .await
        .expect("unknown-envelope order should be readable")
        .expect("unknown-envelope order should remain");
    assert_eq!(
        unchanged
            .gateway_response
            .as_ref()
            .and_then(|response| response[STRIPE_CLIENT_SECRET_ENCRYPTED_KEY].as_str()),
        Some(unknown)
    );
}

#[test]
fn stripe_checkout_is_not_persistable_when_client_secret_encryption_fails() {
    let checkout = json!({
        "gateway": "stripe",
        "client_secret": "pi_test_123_secret_payment_capability",
        "publishable_key": "pk_test_public",
    });

    let error =
        prepare_wallet_gateway_response_for_storage_with_encrypt("stripe", &checkout, |_| None)
            .expect_err("encryption failure must stop persistence");

    assert_eq!(error, "Stripe client_secret 加密失败");
}

#[tokio::test]
async fn stored_legacy_plaintext_client_secret_is_not_replayed() {
    let state = AppState::new().expect("test app state");
    let legacy = json!({
        "gateway": "stripe",
        "client_secret": "pi_legacy_secret_plaintext",
        "publishable_key": "pk_test_public",
    });

    let order = stored_checkout_order("stripe", "pending", Some(u64::MAX), legacy);
    let instructions = wallet_payment_instructions_from_stored(&state, &order).await;
    assert!(instructions.get("client_secret").is_none());
    assert_eq!(instructions["publishable_key"], "pk_test_public");
}

#[tokio::test]
async fn stored_stripe_client_secret_is_only_rehydrated_for_live_pending_orders() {
    let state = AppState::new().expect("test app state");
    let checkout = json!({
        "gateway": "stripe",
        "client_secret": "pi_test_123_secret_payment_capability",
        "publishable_key": "pk_test_public",
    });
    let stored = prepare_wallet_gateway_response_for_storage(
        &state,
        "stripe",
        "po-test",
        "user-test",
        &checkout,
    )
    .expect("Stripe checkout should encrypt");

    for (status, expires_at) in [
        ("paid", Some(u64::MAX)),
        ("credited", Some(u64::MAX)),
        ("expired", Some(u64::MAX)),
        ("pending", Some(0)),
        ("pending", None),
    ] {
        let order = stored_checkout_order("stripe", status, expires_at, stored.clone());
        let instructions = wallet_payment_instructions_from_stored(&state, &order).await;
        assert!(
            instructions.get("client_secret").is_none(),
            "secret was replayed for status={status}, expires_at={expires_at:?}",
        );
        assert_eq!(
            instructions,
            json!({}),
            "checkout capabilities were replayed for status={status}, expires_at={expires_at:?}"
        );
    }

    let live_order = stored_checkout_order(
        "stripe",
        "pending",
        Some(chrono::Utc::now().timestamp().max(0) as u64 + 60),
        stored,
    );
    let live = wallet_payment_instructions_from_stored(&state, &live_order).await;
    assert_eq!(live["publishable_key"], "pk_test_public");
    assert_eq!(
        live["client_secret"],
        "pi_test_123_secret_payment_capability"
    );
}

#[tokio::test]
async fn stored_non_stripe_payment_instructions_are_only_returned_for_live_pending_orders() {
    let state = AppState::new().expect("test app state");
    let checkout = json!({
        "gateway": "alipay",
        "payment_url": "https://pay.example.test/order",
        "payment_params": {
            "out_trade_no": "order-1",
            "sign": "signed-value",
        },
    });
    let now = chrono::Utc::now().timestamp().max(0) as u64;

    let live_order = stored_checkout_order(
        "alipay",
        "pending",
        Some(now.saturating_add(60)),
        checkout.clone(),
    );
    let live = wallet_payment_instructions_from_stored(&state, &live_order).await;
    assert_eq!(live["payment_url"], checkout["payment_url"]);

    for (status, expires_at) in [
        ("paid", Some(now.saturating_add(60))),
        ("credited", Some(now.saturating_add(60))),
        ("pending", Some(now.saturating_sub(1))),
        ("pending", None),
    ] {
        let order = stored_checkout_order("alipay", status, expires_at, checkout.clone());
        let instructions = wallet_payment_instructions_from_stored(&state, &order).await;
        assert_eq!(
            instructions,
            json!({}),
            "status={status} expires={expires_at:?}"
        );
    }
}

#[test]
fn historical_order_payload_does_not_expose_checkout_capabilities() {
    let order = StoredAdminPaymentOrder {
        id: "historical-order".to_string(),
        order_no: "po-historical".to_string(),
        wallet_id: "wallet-historical".to_string(),
        user_id: Some("user-historical".to_string()),
        amount_usd: 10.0,
        pay_amount: Some(72.5),
        pay_currency: Some("CNY".to_string()),
        exchange_rate: Some(7.25),
        refunded_amount_usd: 0.0,
        refundable_amount_usd: 0.0,
        payment_method: "alipay".to_string(),
        payment_provider: Some("alipay".to_string()),
        order_kind: WALLET_RECHARGE_ORDER_KIND.to_string(),
        gateway_order_id: Some("gateway-historical".to_string()),
        gateway_response: Some(json!({
            "gateway": "alipay",
            "payment_url": "https://pay.example.test/historical",
            "payment_params": {"out_trade_no": "po-historical", "sign": "signed"},
        })),
        status: "credited".to_string(),
        // SQL adapters expose this field in seconds despite its legacy
        // name; the public projection must preserve that meaning.
        created_at_unix_ms: 1_700_000_000,
        paid_at_unix_secs: Some(1_700_000_001),
        credited_at_unix_secs: Some(1_700_000_002),
        expires_at_unix_secs: Some(1_700_000_003),
    };

    let payload = wallet_payment_order_payload_from_record(&order);
    assert_eq!(payload["gateway_response"], json!({}));
    assert_eq!(payload["created_at"], "2023-11-14T22:13:20Z");
}

#[test]
fn unexpected_client_secret_is_removed_for_non_stripe_storage() {
    let state = AppState::new().expect("test app state");
    let checkout = json!({
        "gateway": "alipay",
        "payment_url": "https://pay.example.test/order",
        "client_secret": "pi_injected_secret_should_not_survive",
        "provider_private_token": "should_not_survive",
        "payment_params": {
            "client_secret": "pi_nested_secret_should_not_survive",
            "order_no": "order-1",
            "out_trade_no": "order-1",
            "sign": "signed-value",
            "nested": {"authorization": "Bearer secret"},
            "array": ["secret"],
        },
    });

    let stored = prepare_wallet_gateway_response_for_storage(
        &state,
        "alipay",
        "po-test",
        "user-test",
        &checkout,
    )
    .expect("non-Stripe checkout should project");
    assert!(stored.get("client_secret").is_none());
    assert!(stored.get("provider_private_token").is_none());
    assert!(stored["payment_params"].get("client_secret").is_none());
    assert!(stored["payment_params"].get("nested").is_none());
    assert!(stored["payment_params"].get("array").is_none());
    assert_eq!(stored["payment_params"]["out_trade_no"], "order-1");
    assert_eq!(stored["payment_params"]["sign"], "signed-value");
    assert_eq!(stored["payment_url"], checkout["payment_url"]);
}

#[test]
fn checkout_claim_metadata_is_persisted_but_never_exposed() {
    let state = AppState::new().expect("test app state");
    let checkout = attach_wallet_recharge_claim_token(
        json!({
            "gateway": "alipay",
            "payment_url": "https://pay.example.test/order",
            "payment_channel": "alipay",
        }),
        "wrc_test_claim",
    );

    let stored = prepare_wallet_gateway_response_for_storage(
        &state,
        "alipay",
        "po-test",
        "user-test",
        &checkout,
    )
    .expect("checkout claim should be persistable");
    assert_eq!(
        stored
            .get("checkout_claim_token")
            .and_then(serde_json::Value::as_str),
        Some("wrc_test_claim")
    );
    let public = sanitize_wallet_gateway_response(Some(stored));
    assert!(public.get("checkout_claim_token").is_none());
}

#[tokio::test]
async fn idempotent_replay_hides_expired_non_stripe_checkout() {
    let state = AppState::new().expect("test app state");
    let order = StoredAdminPaymentOrder {
        id: "expired-replay-order".to_string(),
        order_no: "po_idem_expired".to_string(),
        wallet_id: "wallet-expired-replay".to_string(),
        user_id: Some("user-expired-replay".to_string()),
        amount_usd: 10.0,
        pay_amount: Some(72.5),
        pay_currency: Some("CNY".to_string()),
        exchange_rate: Some(7.25),
        refunded_amount_usd: 0.0,
        refundable_amount_usd: 0.0,
        payment_method: "alipay".to_string(),
        payment_provider: Some("alipay".to_string()),
        order_kind: WALLET_RECHARGE_ORDER_KIND.to_string(),
        gateway_order_id: Some("po_idem_expired".to_string()),
        gateway_response: Some(json!({
            "gateway": "alipay",
            "payment_url": "https://pay.example.test/expired",
            "payment_channel": "alipay",
        })),
        status: "pending".to_string(),
        created_at_unix_ms: 0,
        paid_at_unix_secs: None,
        credited_at_unix_secs: None,
        expires_at_unix_secs: Some(0),
    };

    assert_eq!(
        wallet_recharge_replay_payment_instructions(&state, &order).await,
        json!({}),
    );
}

#[test]
fn effective_matcher_rejects_a_competing_request_with_a_different_usd_amount() {
    let order = StoredAdminPaymentOrder {
        id: "placeholder-order".to_string(),
        order_no: "po_idem_placeholder".to_string(),
        wallet_id: "wallet-1".to_string(),
        user_id: Some("user-1".to_string()),
        amount_usd: 10.0,
        pay_amount: Some(72.5),
        pay_currency: Some("CNY".to_string()),
        exchange_rate: Some(7.25),
        refunded_amount_usd: 0.0,
        refundable_amount_usd: 0.0,
        payment_method: "alipay".to_string(),
        payment_provider: Some("alipay".to_string()),
        order_kind: WALLET_RECHARGE_ORDER_KIND.to_string(),
        gateway_order_id: Some("po_idem_placeholder".to_string()),
        gateway_response: Some(json!({
            "gateway": "alipay",
            "payment_channel": "alipay",
            "integration_status": "checkout_pending",
        })),
        status: "pending".to_string(),
        created_at_unix_ms: 0,
        paid_at_unix_secs: None,
        credited_at_unix_secs: None,
        expires_at_unix_secs: Some(u64::MAX),
    };

    assert!(!wallet_recharge_order_matches_effective_request(
        &order, "alipay", "alipay", 11.0, 79.75, "CNY", 7.25,
    ));
    assert!(wallet_recharge_order_matches_effective_request(
        &order, "alipay", "alipay", 10.0, 72.5, "CNY", 7.25,
    ));
    assert!(!wallet_recharge_order_matches_effective_request(
        &order, "alipay", "wxpay", 10.0, 72.5, "CNY", 7.25,
    ));
    assert!(!wallet_recharge_order_matches_effective_request(
        &order, "alipay", "alipay", 10.0, 72.51, "CNY", 7.25,
    ));
    assert!(!wallet_recharge_order_matches_effective_request(
        &order, "alipay", "alipay", 10.0, 72.5, "USD", 7.25,
    ));
    assert!(!wallet_recharge_order_matches_effective_request(
        &order, "alipay", "alipay", 10.0, 72.5, "CNY", 7.26,
    ));
}

#[test]
fn effective_matcher_still_runs_when_existing_order_has_checkout_evidence() {
    let mut order = StoredAdminPaymentOrder {
        id: "checkout-order".to_string(),
        order_no: "po_idem_checkout".to_string(),
        wallet_id: "wallet-1".to_string(),
        user_id: Some("user-1".to_string()),
        amount_usd: 10.0,
        pay_amount: Some(72.5),
        pay_currency: Some("CNY".to_string()),
        exchange_rate: Some(7.25),
        refunded_amount_usd: 0.0,
        refundable_amount_usd: 0.0,
        payment_method: "alipay".to_string(),
        payment_provider: Some("alipay".to_string()),
        order_kind: WALLET_RECHARGE_ORDER_KIND.to_string(),
        gateway_order_id: Some("gw-1".to_string()),
        gateway_response: Some(json!({
            "gateway": "alipay",
            "payment_channel": "alipay",
            "payment_url": "https://pay.example.test/gw-1"
        })),
        status: "pending".to_string(),
        created_at_unix_ms: 1_700_000_000_000,
        paid_at_unix_secs: None,
        credited_at_unix_secs: None,
        expires_at_unix_secs: Some(u64::MAX),
    };

    assert!(wallet_recharge_order_matches_effective_request(
        &order, "alipay", "alipay", 10.0, 72.5, "CNY", 7.25,
    ));
    assert!(!wallet_recharge_order_matches_effective_request(
        &order, "alipay", "alipay", 11.0, 79.75, "CNY", 7.25,
    ));
}

#[test]
fn effective_matcher_accepts_legacy_epay_channel_alias() {
    let order = StoredAdminPaymentOrder {
        id: "legacy-epay-order".to_string(),
        order_no: "po_legacy_epay".to_string(),
        wallet_id: "wallet-legacy-epay".to_string(),
        user_id: Some("user-legacy-epay".to_string()),
        amount_usd: 10.0,
        pay_amount: Some(72.5),
        pay_currency: Some("CNY".to_string()),
        exchange_rate: Some(7.25),
        refunded_amount_usd: 0.0,
        refundable_amount_usd: 0.0,
        // Older EPay rows stored the selected channel in payment_method.
        payment_method: "alipay".to_string(),
        payment_provider: Some("epay".to_string()),
        order_kind: WALLET_RECHARGE_ORDER_KIND.to_string(),
        gateway_order_id: Some("po_legacy_epay".to_string()),
        gateway_response: Some(json!({
            "gateway": "epay",
            "integration_status": "checkout_pending",
        })),
        status: "pending".to_string(),
        created_at_unix_ms: 0,
        paid_at_unix_secs: None,
        credited_at_unix_secs: None,
        expires_at_unix_secs: Some(u64::MAX),
    };

    assert!(wallet_recharge_order_matches_effective_request(
        &order, "epay", "alipay", 10.0, 72.5, "CNY", 7.25,
    ));
    assert!(!wallet_recharge_order_matches_effective_request(
        &order, "epay", "wxpay", 10.0, 72.5, "CNY", 7.25,
    ));
    assert!(!wallet_recharge_order_matches_effective_request(
        &order, "alipay", "alipay", 10.0, 72.5, "CNY", 7.25,
    ));
}

#[tokio::test]
async fn replay_instructions_are_withheld_after_checkout_race_credits_order() {
    let state = AppState::new().expect("test app state");
    let mut order = StoredAdminPaymentOrder {
        id: "credited-checkout-order".to_string(),
        order_no: "po_credited_checkout".to_string(),
        wallet_id: "wallet-1".to_string(),
        user_id: Some("user-1".to_string()),
        amount_usd: 10.0,
        pay_amount: Some(72.5),
        pay_currency: Some("CNY".to_string()),
        exchange_rate: Some(7.25),
        refunded_amount_usd: 0.0,
        refundable_amount_usd: 0.0,
        payment_method: "alipay".to_string(),
        payment_provider: Some("alipay".to_string()),
        order_kind: WALLET_RECHARGE_ORDER_KIND.to_string(),
        gateway_order_id: Some("gw-1".to_string()),
        gateway_response: Some(json!({
            "gateway": "alipay",
            "payment_channel": "alipay",
            "payment_url": "https://pay.example.test/gw-1"
        })),
        status: "credited".to_string(),
        created_at_unix_ms: 1_700_000_000_000,
        paid_at_unix_secs: Some(1_700_000_010),
        credited_at_unix_secs: Some(1_700_000_010),
        expires_at_unix_secs: Some(u64::MAX),
    };

    assert!(wallet_recharge_order_is_settled(&order));
    assert_eq!(
        super::wallet_recharge_replay_payment_instructions(&state, &order).await,
        json!({}),
    );

    order.status = "paid".to_string();
    assert!(wallet_recharge_order_is_settled(&order));
    order.status = "pending".to_string();
    assert!(!wallet_recharge_order_is_settled(&order));
    order.status = "failed".to_string();
    assert!(!wallet_recharge_order_is_settled(&order));
}

#[test]
fn test_recharge_replay_hides_expired_or_non_pending_instructions() {
    let expired = json!({
        "status": "pending",
        "expires_at": "2000-01-01T00:00:00Z",
        "gateway_response": {
            "gateway": "alipay",
            "payment_url": "https://pay.example.test/expired"
        }
    });
    assert_eq!(
        wallet_test_recharge_replay_payment_instructions(&expired),
        json!({})
    );

    let paid = json!({
        "status": "credited",
        "expires_at": "2999-01-01T00:00:00Z",
        "gateway_response": {
            "gateway": "alipay",
            "payment_url": "https://pay.example.test/paid"
        }
    });
    assert_eq!(
        wallet_test_recharge_replay_payment_instructions(&paid),
        json!({})
    );
}

#[test]
fn test_recharge_idempotency_matches_all_client_amount_fields() {
    let order = json!({
        "amount_usd": 10.0,
        "payment_method": "alipay",
        "payment_provider": "alipay",
        "payment_channel": "alipay",
        "pay_amount": 72.5,
        "pay_currency": "CNY",
        "exchange_rate": 7.25,
        "gateway_response": {
            "gateway": "alipay",
            "payment_channel": "alipay"
        }
    });
    let payload = NormalizedWalletCreateRechargeRequest {
        amount_usd: 10.0,
        payment_method: "alipay".to_string(),
        payment_provider: Some("alipay".to_string()),
        payment_channel: Some("alipay".to_string()),
        pay_amount: Some(72.5),
        pay_currency: Some("CNY".to_string()),
        exchange_rate: Some(7.25),
        idempotency_key: Some("recharge-match".to_string()),
    };
    assert!(wallet_test_recharge_payload_matches_request(
        &order, &payload
    ));

    let mut changed = payload.clone();
    changed.pay_amount = Some(72.51);
    assert!(!wallet_test_recharge_payload_matches_request(
        &order, &changed
    ));
    changed = payload.clone();
    changed.pay_currency = Some("USD".to_string());
    assert!(!wallet_test_recharge_payload_matches_request(
        &order, &changed
    ));
    changed = payload;
    changed.exchange_rate = Some(7.26);
    assert!(!wallet_test_recharge_payload_matches_request(
        &order, &changed
    ));
}

#[test]
fn epay_idempotency_includes_legacy_payment_method_channel_shorthand() {
    let order = StoredAdminPaymentOrder {
        id: "epay-idempotent-order".to_string(),
        order_no: "po_idem_epay".to_string(),
        wallet_id: "wallet-epay".to_string(),
        user_id: Some("user-epay".to_string()),
        amount_usd: 10.0,
        pay_amount: Some(72.5),
        pay_currency: Some("CNY".to_string()),
        exchange_rate: Some(7.25),
        refunded_amount_usd: 0.0,
        refundable_amount_usd: 0.0,
        payment_method: "epay".to_string(),
        payment_provider: Some("epay".to_string()),
        order_kind: WALLET_RECHARGE_ORDER_KIND.to_string(),
        gateway_order_id: Some("po_idem_epay".to_string()),
        gateway_response: Some(json!({
            "gateway": "epay",
            "payment_channel": "alipay",
            "integration_status": "checkout_pending"
        })),
        status: "pending".to_string(),
        created_at_unix_ms: 0,
        paid_at_unix_secs: None,
        credited_at_unix_secs: None,
        expires_at_unix_secs: Some(u64::MAX),
    };
    let payload = |payment_method: &str, payment_channel: Option<&str>| {
        NormalizedWalletCreateRechargeRequest {
            amount_usd: 10.0,
            payment_method: payment_method.to_string(),
            payment_provider: Some("epay".to_string()),
            payment_channel: payment_channel.map(str::to_string),
            pay_amount: Some(72.5),
            pay_currency: Some("CNY".to_string()),
            exchange_rate: Some(7.25),
            idempotency_key: Some("epay-channel-regression".to_string()),
        }
    };

    assert!(wallet_recharge_order_matches_request(
        &order,
        &payload("alipay", None),
    ));
    assert!(!wallet_recharge_order_matches_request(
        &order,
        &payload("wxpay", None),
    ));
    assert!(!wallet_recharge_order_matches_request(
        &order,
        &payload("alipay", Some("wxpay")),
    ));

    let legacy_order = StoredAdminPaymentOrder {
        payment_method: "alipay".to_string(),
        gateway_response: Some(json!({
            "gateway": "epay",
            "integration_status": "checkout_pending"
        })),
        ..order
    };
    assert!(wallet_recharge_order_matches_request(
        &legacy_order,
        &payload("alipay", None),
    ));
    assert!(!wallet_recharge_order_matches_request(
        &legacy_order,
        &payload("wxpay", None),
    ));

    let mut direct_provider_payload = payload("alipay", None);
    direct_provider_payload.payment_provider = Some("alipay".to_string());
    assert!(!wallet_recharge_order_matches_request(
        &legacy_order,
        &direct_provider_payload,
    ));
}

#[test]
fn test_epay_idempotency_includes_legacy_payment_method_channel_shorthand() {
    let order = json!({
        "amount_usd": 10.0,
        "payment_method": "epay",
        "payment_provider": "epay",
        "pay_amount": 72.5,
        "pay_currency": "CNY",
        "exchange_rate": 7.25,
        "gateway_response": {
            "gateway": "epay",
            "payment_channel": "alipay"
        }
    });
    let payload = |payment_method: &str| NormalizedWalletCreateRechargeRequest {
        amount_usd: 10.0,
        payment_method: payment_method.to_string(),
        payment_provider: Some("epay".to_string()),
        payment_channel: None,
        pay_amount: Some(72.5),
        pay_currency: Some("CNY".to_string()),
        exchange_rate: Some(7.25),
        idempotency_key: Some("epay-channel-regression-json".to_string()),
    };
    assert!(wallet_test_recharge_payload_matches_request(
        &order,
        &payload("alipay")
    ));
    assert!(!wallet_test_recharge_payload_matches_request(
        &order,
        &payload("wxpay")
    ));

    let legacy_order = json!({
        "amount_usd": 10.0,
        "payment_method": "alipay",
        "payment_provider": "epay",
        "pay_amount": 72.5,
        "pay_currency": "CNY",
        "exchange_rate": 7.25,
        "gateway_response": {
            "gateway": "epay"
        }
    });
    assert!(wallet_test_recharge_payload_matches_request(
        &legacy_order,
        &payload("alipay")
    ));
    assert!(!wallet_test_recharge_payload_matches_request(
        &legacy_order,
        &payload("wxpay")
    ));
}

#[test]
fn direct_gateway_channels_normalize_configured_channel_case() {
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
            {"channel": "NATIVE", "display_name": "Native", "fee_rate": 0.0},
            {"channel": "H5", "display_name": "H5", "fee_rate": 0.0},
            {"channel": "APP", "display_name": "Unsupported", "fee_rate": 0.0}
        ]),
        created_at_unix_secs: 0,
        updated_at_unix_secs: 0,
    };

    let channels = super::direct_gateway_channels("WXPAY", &record);
    assert_eq!(
        channels
            .iter()
            .map(|channel| channel.channel.as_str())
            .collect::<Vec<_>>(),
        vec!["native", "h5"]
    );
    let selected = super::resolve_direct_gateway_channel("wxpay", &record, Some("NATIVE"))
        .expect("configured channel should resolve case-insensitively");
    assert_eq!(selected.channel, "native");
}

#[test]
fn recharge_payment_breakdown_rejects_non_finite_inputs_and_overflow() {
    assert!(wallet_recharge_payment_breakdown(10.0, "CNY", f64::NAN, 0.0).is_err());
    assert!(wallet_recharge_payment_breakdown(10.0, "CNY", 7.0, f64::INFINITY).is_err());
    assert!(wallet_recharge_payment_breakdown(f64::MAX, "CNY", f64::MAX, 0.0).is_err());
    let breakdown =
        wallet_recharge_payment_breakdown(10.0, "CNY", 7.0, 2.5).expect("valid recharge amounts");
    assert!(breakdown.base_pay_amount.is_finite());
    assert!(breakdown.fee_amount.is_finite());
    assert!(breakdown.pay_amount.is_finite());
    assert_eq!(
        breakdown,
        WalletRechargePaymentBreakdown {
            base_pay_amount: 70.0,
            fee_amount: 1.75,
            pay_amount: 71.75,
            exchange_rate: 7.0,
        }
    );
}

#[test]
fn usd_recharge_uses_unit_exchange_rate_for_amount_order_and_fee() {
    let breakdown = wallet_recharge_payment_breakdown(10.0, "USD", 7.2, 2.5)
        .expect("USD recharge should use canonical rate");
    assert_eq!(breakdown.exchange_rate, 1.0);
    assert_eq!(
        (
            breakdown.base_pay_amount,
            breakdown.fee_amount,
            breakdown.pay_amount
        ),
        (10.0, 0.25, 10.25)
    );
}
