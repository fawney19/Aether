use super::{
    alipay_precreate_business_refusal, decode_payment_base64_with_limit, gateway_refund_proof,
    payment_callback_key, payment_callback_projection, payment_payload_hash,
    public_payment_http_client, rsa_sha256_sign_base64, rsa_sha256_verify_base64,
    validate_public_payment_resolved_addrs, validated_payment_identifier,
    wxpay_notify_payment_channel, wxpay_refund_status, DirectGatewayConfig,
    DirectGatewayRefundResult, MAX_PAYMENT_GATEWAY_ID_BYTES,
};
use aws_lc_rs::encoding::{AsDer, Pkcs8V1Der, PublicKeyX509Der};
use aws_lc_rs::rsa::{KeyPair as AwsRsaKeyPair, KeySize};
use aws_lc_rs::signature::KeyPair as _;
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::json;
use std::net::SocketAddr;

#[test]
fn direct_gateway_config_debug_output_redacts_decrypted_secrets() {
    let config = DirectGatewayConfig {
        record: aether_data_contracts::repository::billing::PaymentGatewayConfigRecord {
            provider: "stripe".to_string(),
            enabled: true,
            endpoint_url: "https://example.test".to_string(),
            callback_base_url: None,
            merchant_id: "merchant".to_string(),
            merchant_key_encrypted: Some("gateway-ciphertext-canary".to_string()),
            pay_currency: "USD".to_string(),
            usd_exchange_rate: 1.0,
            min_recharge_usd: 1.0,
            channels_json: json!({}),
            created_at_unix_secs: 1,
            updated_at_unix_secs: 1,
        },
        config: serde_json::Map::from_iter([(
            "private_config".to_string(),
            json!("gateway-config-canary"),
        )]),
        secrets: serde_json::Map::from_iter([(
            "private_key".to_string(),
            json!("gateway-plaintext-secret-canary"),
        )]),
    };

    let debug = format!("{config:?}");
    assert!(debug.contains("[REDACTED]"));
    for secret in [
        "gateway-ciphertext-canary",
        "gateway-config-canary",
        "gateway-plaintext-secret-canary",
    ] {
        assert!(
            !debug.contains(secret),
            "debug output leaked {secret}: {debug}"
        );
    }
}

#[test]
fn payment_rsa_sha256_keeps_pem_and_base64_compatibility() {
    let key_pair = AwsRsaKeyPair::generate(KeySize::Rsa2048)
        .expect("2048-bit test RSA private key should generate");
    let pkcs8 = AsDer::<Pkcs8V1Der<'static>>::as_der(&key_pair)
        .expect("test RSA private key should encode as PKCS#8");
    let spki = AsDer::<PublicKeyX509Der<'static>>::as_der(key_pair.public_key())
        .expect("test RSA public key should encode as SPKI");
    let private_key = format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----",
        STANDARD.encode(pkcs8.as_ref())
    );
    let public_key = STANDARD.encode(spki.as_ref());
    let message = "Aether payment signature compatibility";
    let signature =
        rsa_sha256_sign_base64(&private_key, message).expect("PKCS#8 PEM key should sign");

    assert!(rsa_sha256_verify_base64(&public_key, message, &signature)
        .expect("bare-base64 SPKI key should verify"));
    assert!(
        !rsa_sha256_verify_base64(&public_key, "tampered", &signature)
            .expect("valid but mismatched signature should return false")
    );
    assert_eq!(
        rsa_sha256_verify_base64(&public_key, message, "not-base64"),
        Err("签名 base64 解码失败".to_string())
    );
}

#[test]
fn payment_base64_decode_enforces_its_allocation_limit() {
    assert_eq!(
        decode_payment_base64_with_limit("YWI=", 2, "invalid").expect("two decoded bytes"),
        b"ab"
    );
    assert_eq!(
        decode_payment_base64_with_limit("AAAA", 2, "invalid"),
        Err("invalid".to_string())
    );
    assert_eq!(
        decode_payment_base64_with_limit("AAAAA", 2, "invalid"),
        Err("invalid".to_string())
    );
}

#[test]
fn wxpay_notify_trade_type_maps_to_the_stored_checkout_channel() {
    for (trade_type, expected) in [
        ("NATIVE", "native"),
        ("MWEB", "h5"),
        ("JSAPI", "jsapi"),
        (" native ", "native"),
    ] {
        assert_eq!(
            wxpay_notify_payment_channel(&json!({ "trade_type": trade_type }))
                .expect("supported trade type should map"),
            expected
        );
    }
}

#[test]
fn wxpay_notify_trade_type_is_required_and_rejects_uncreated_channels() {
    assert!(wxpay_notify_payment_channel(&json!({})).is_err());
    assert!(wxpay_notify_payment_channel(&json!({ "trade_type": "APP" })).is_err());
}

#[test]
fn direct_refund_requires_an_explicit_success_terminal_state() {
    for status in ["PROCESSING", "pending"] {
        let result = DirectGatewayRefundResult {
            gateway_refund_id: "refund-1".to_string(),
            status: status.to_string(),
            proof: json!({}),
        };
        assert!(result.is_pending());
        assert!(!result.is_succeeded());
    }

    for status in ["SUCCESS", "success"] {
        let result = DirectGatewayRefundResult {
            gateway_refund_id: "refund-1".to_string(),
            status: status.to_string(),
            proof: json!({}),
        };
        assert!(result.is_succeeded());
        assert!(!result.is_pending());
    }

    for status in ["CLOSED", "ABNORMAL", "unknown"] {
        let result = DirectGatewayRefundResult {
            gateway_refund_id: "refund-1".to_string(),
            status: status.to_string(),
            proof: json!({}),
        };
        assert!(!result.is_succeeded());
        assert!(!result.is_pending());
    }
}

#[test]
fn payment_identifiers_reject_secret_bearing_or_oversized_values() {
    for value in [
        "Authorization: Bearer top-secret",
        "https://internal.example/refund?token=top-secret",
        "payer/openid",
        "refund id with spaces",
    ] {
        assert!(validated_payment_identifier(value, "test", 128).is_err());
    }
    assert!(validated_payment_identifier(
        &"a".repeat(MAX_PAYMENT_GATEWAY_ID_BYTES + 1),
        "test",
        MAX_PAYMENT_GATEWAY_ID_BYTES,
    )
    .is_err());
    assert_eq!(
        validated_payment_identifier(" rf_123-ABC ", "test", 128)
            .expect("safe identifier should pass"),
        "rf_123-ABC"
    );
}

#[test]
fn callback_projection_contains_only_the_persistence_allowlist() {
    let raw = json!({
        "authorization": "Bearer payment-secret",
        "url": "https://internal.example/callback?token=secret",
        "payer": {"openid": "openid-secret"},
        "credential": "gateway-credential"
    });
    let raw_hash = payment_payload_hash(&raw).expect("raw callback should be hashable");
    assert_eq!(raw_hash.len(), 64);

    let projection = payment_callback_projection(
        "wxpay",
        "order-1",
        Some("transaction-1"),
        12.34,
        "CNY",
        "success",
    );
    let object = projection
        .as_object()
        .expect("callback projection should be an object");
    assert_eq!(object.len(), 8);
    for key in [
        "gateway",
        "order_no",
        "gateway_order_id",
        "amount",
        "currency",
        "status",
        "signature_valid",
        "processed_at",
    ] {
        assert!(object.contains_key(key), "missing safe field: {key}");
    }
    let encoded = projection.to_string();
    for sensitive in [
        "payment-secret",
        "?token=secret",
        "openid-secret",
        "gateway-credential",
        "payer",
        "openid",
        "credential",
        "Bearer",
    ] {
        assert!(!encoded.contains(sensitive));
    }
}

#[test]
fn gateway_refund_proof_contains_only_fixed_fields() {
    let proof = gateway_refund_proof(
        "alipay",
        "gateway-refund-1",
        "success",
        "order-1",
        "refund-1",
        8.5,
        "CNY",
    );
    let object = proof
        .as_object()
        .expect("gateway refund proof should be an object");
    assert_eq!(object.len(), 8);
    assert!(object
        .get("processed_at")
        .and_then(|v| v.as_str())
        .is_some());
    for forbidden in ["payload", "payer", "openid", "credential", "message"] {
        assert!(!proof.to_string().contains(forbidden));
    }
}

#[test]
fn callback_keys_and_wxpay_refund_statuses_are_bounded_allowlists() {
    let hash = "a".repeat(64);
    let long_event_id = "b".repeat(MAX_PAYMENT_GATEWAY_ID_BYTES);
    assert_eq!(
        payment_callback_key("wxpay", Some(&long_event_id), &hash)
            .expect("valid long event IDs should use a bounded hash key"),
        format!("wxpay:{hash}")
    );
    assert_eq!(wxpay_refund_status(Some("SUCCESS")), "success");
    assert_eq!(wxpay_refund_status(Some("PROCESSING")), "processing");
    for status in [
        Some("CLOSED"),
        Some("ABNORMAL"),
        Some("credential=secret"),
        None,
    ] {
        assert_eq!(wxpay_refund_status(status), "failed");
    }
}

#[test]
fn stripe_checkout_does_not_replay_cancelled_idempotent_intent() {
    assert!(super::stripe_checkout_response_is_canceled(&json!({
        "id": "pi_cancelled",
        "status": "canceled",
        "client_secret": "pi_cancelled_secret"
    })));
    assert!(super::stripe_checkout_response_is_canceled(&json!({
        "status": " CANCELED "
    })));
    assert!(!super::stripe_checkout_response_is_canceled(&json!({
        "status": "requires_payment_method"
    })));
    assert!(!super::stripe_checkout_response_is_canceled(&json!({
        "id": "pi_missing_status"
    })));
}

#[test]
fn alipay_precreate_fallback_requires_a_parsed_business_refusal() {
    assert!(alipay_precreate_business_refusal(&json!({
        "code": "40004",
        "msg": "Business Failed",
        "sub_code": "ACQ.INVALID_PARAMETER"
    })));
    // Alipay sometimes omits sub_code for a regular 4xx rejection. The
    // HTTP response is still an explicit business refusal in that case.
    assert!(alipay_precreate_business_refusal(&json!({
        "code": "40001"
    })));

    for response in [
        json!({"code": "20000", "sub_code": "ACQ.SYSTEM_ERROR"}),
        json!({"code": "40004", "sub_code": "ACQ.SYSTEM_ERROR"}),
        json!({"code": "40004", "sub_code": "REQUEST_TIMEOUT"}),
        json!({"code": "10000", "qr_code": "https://qr.example"}),
        json!({"msg": "missing code"}),
    ] {
        assert!(
            !alipay_precreate_business_refusal(&response),
            "response must not trigger a page-pay fallback: {response}"
        );
    }
}

#[tokio::test]
async fn payment_http_client_rejects_private_targets_before_connecting() {
    for target in [
        "https://127.0.0.1/payment",
        "https://169.254.169.254/latest/meta-data",
        "https://[::1]/payment",
    ] {
        let url = url::Url::parse(target).expect("test URL should parse");
        assert!(
            public_payment_http_client(&url).await.is_err(),
            "private payment target should fail: {target}"
        );
    }
}

#[test]
fn stripe_api_origin_allows_only_benchmarking_addresses() {
    let fake = SocketAddr::from(([198, 18, 75, 234], 443));
    for raw_url in [
        "https://api.stripe.com/v1/payment_intents",
        "https://API.STRIPE.COM:443/v1/payment_intents",
    ] {
        let url = url::Url::parse(raw_url).expect("Stripe URL should parse");
        assert!(validate_public_payment_resolved_addrs(&url, &[fake]).is_ok());
    }
    assert!(validate_public_payment_resolved_addrs(
        &url::Url::parse("https://api.stripe.com/v1/payment_intents").unwrap(),
        &[fake, SocketAddr::from(([127, 0, 0, 1], 443))],
    )
    .is_err());
}

#[test]
fn custom_or_non_default_payment_origins_reject_benchmarking_addresses() {
    let fake = SocketAddr::from(([198, 18, 75, 234], 443));
    for raw_url in [
        "https://payments.example.test/v1/payment_intents",
        "https://api.stripe.com:8443/v1/payment_intents",
        "http://api.stripe.com/v1/payment_intents",
        "https://api.stripe.com.evil.test/v1/payment_intents",
        "https://api.stripe.com/v1/payment_intents?redirect=internal",
        "https://api.stripe.com/v1/payment_intents#fragment",
    ] {
        let url = url::Url::parse(raw_url).expect("test URL should parse");
        assert!(validate_public_payment_resolved_addrs(&url, &[fake]).is_err());
    }
}
