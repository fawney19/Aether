use super::{
    build_epay_checkout_url, configured_epay_channels, epay_callback_base_url,
    epay_callback_projection, epay_sign, epay_signature_valid, resolve_epay_channel,
    EpayCheckoutInput, EpayMerchantConfig,
};
use chrono::Utc;
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn epay_sign_excludes_sign_type_sign_and_empty_values() {
    let mut params = BTreeMap::new();
    params.insert("pid".to_string(), "1001".to_string());
    params.insert("out_trade_no".to_string(), "po_1".to_string());
    params.insert("money".to_string(), "10.00".to_string());
    params.insert("empty".to_string(), "".to_string());
    params.insert("sign_type".to_string(), "MD5".to_string());
    let sign = epay_sign(&params, "secret");
    params.insert("sign".to_string(), sign.clone());
    assert!(epay_signature_valid(&params, "secret"));
    assert!(!epay_signature_valid(&params, "wrong"));
}

#[test]
fn epay_config_debug_output_redacts_merchant_credentials() {
    let mut config = test_epay_config(json!({"private": "epay-channel-canary"}));
    config.endpoint_url = "https://pay.example/?token=epay-endpoint-canary".to_string();
    config.callback_base_url = Some("https://callback.example/epay-callback-canary".to_string());
    config.merchant_key = "epay-merchant-key-canary".to_string();

    let debug = format!("{config:?}");
    assert!(debug.contains("[REDACTED]"));
    for secret in [
        "epay-channel-canary",
        "epay-endpoint-canary",
        "epay-callback-canary",
        "epay-merchant-key-canary",
    ] {
        assert!(!debug.contains(secret), "debug output leaked {secret}");
    }
}

#[test]
fn configured_epay_channels_do_not_invent_defaults() {
    let mut config = test_epay_config(json!([
        {"channel": " Alipay ", "display_name": "支付宝", "fee_rate": 2.5},
        {"type": "wxpay", "display_name": "", "fee_rate": "1.2"},
        {"display_name": "缺少通道值"}
    ]));

    let channels = configured_epay_channels(&config);
    assert_eq!(channels.len(), 2);
    assert_eq!(channels[0].channel, "Alipay");
    assert_eq!(channels[0].display_name, "支付宝");
    assert_eq!(channels[0].fee_rate, 2.5);
    assert_eq!(channels[1].channel, "wxpay");
    assert_eq!(channels[1].display_name, "wxpay");
    assert_eq!(channels[1].fee_rate, 1.2);
    assert_eq!(
        resolve_epay_channel(&config, None).map(|channel| channel.channel),
        Ok("Alipay".to_string())
    );
    assert_eq!(
        resolve_epay_channel(&config, Some("WXPAY")).map(|channel| channel.channel),
        Ok("wxpay".to_string())
    );
    assert_eq!(
        resolve_epay_channel(&config, Some("manual")),
        Err("支付通道未配置或已停用")
    );

    config.channels = json!([]);
    assert!(configured_epay_channels(&config).is_empty());
    assert_eq!(
        resolve_epay_channel(&config, None),
        Err("支付网关未配置可用通道")
    );
}

#[test]
fn epay_checkout_uses_post_form_payload_and_submit_endpoint() {
    let mut config = test_epay_config(json!([]));
    config.endpoint_url = "https://pay.example.com/".to_string();

    let checkout = build_epay_checkout_url(
        &config,
        &EpayCheckoutInput {
            order_no: "po_test".to_string(),
            channel: "alipay".to_string(),
            subject: "钱包充值".to_string(),
            pay_amount: 10.0,
            notify_url: "https://aether.example.com/api/payment/epay/notify".to_string(),
            return_url: "https://aether.example.com/api/payment/epay/return".to_string(),
        },
    )
    .expect("valid HTTPS endpoint should build checkout");

    assert_eq!(
        checkout["payment_url"],
        "https://pay.example.com/submit.php"
    );
    assert_eq!(checkout["submit_method"], "POST");
    assert_eq!(checkout["payment_params"]["pid"], "1000");
    assert_eq!(checkout["payment_params"]["type"], "alipay");
    assert_eq!(checkout["payment_params"]["out_trade_no"], "po_test");
    assert_eq!(checkout["payment_params"]["money"], "10.00");
    assert_eq!(checkout["payment_params"]["sign_type"], "MD5");
    assert!(checkout["payment_params"]["sign"]
        .as_str()
        .is_some_and(|value| !value.is_empty()));

    config.endpoint_url = "https://pay.example.com/submit.php".to_string();
    let checkout = build_epay_checkout_url(
        &config,
        &EpayCheckoutInput {
            order_no: format!("po_{}", Utc::now().timestamp()),
            channel: "wxpay".to_string(),
            subject: "钱包充值".to_string(),
            pay_amount: 1.0,
            notify_url: "https://aether.example.com/api/payment/epay/notify".to_string(),
            return_url: "https://aether.example.com/api/payment/epay/return".to_string(),
        },
    )
    .expect("valid HTTPS endpoint should build checkout");
    assert_eq!(
        checkout["payment_url"],
        "https://pay.example.com/submit.php"
    );
}

#[test]
fn epay_checkout_rejects_executable_or_insecure_endpoint_urls() {
    for endpoint_url in [
        "javascript:alert(document.domain)",
        "data:text/html,attack",
        "http://pay.example.com/submit.php",
        "/submit.php",
    ] {
        let mut config = test_epay_config(json!([]));
        config.endpoint_url = endpoint_url.to_string();
        let result = build_epay_checkout_url(
            &config,
            &EpayCheckoutInput {
                order_no: "po_unsafe".to_string(),
                channel: "alipay".to_string(),
                subject: "wallet recharge".to_string(),
                pay_amount: 1.0,
                notify_url: "https://aether.example/api/payment/epay/notify".to_string(),
                return_url: "https://aether.example/api/payment/epay/return".to_string(),
            },
        );
        assert!(
            result.is_err(),
            "unsafe endpoint should fail: {endpoint_url}"
        );
    }
}

#[test]
fn epay_callback_base_requires_explicit_https_configuration() {
    assert_eq!(
        epay_callback_base_url(Some("https://aether.example/")),
        Some("https://aether.example".to_string())
    );
    assert_eq!(epay_callback_base_url(Some("http://aether.example")), None);
    assert_eq!(
        epay_callback_base_url(Some("https://user:secret@aether.example")),
        None
    );
}

#[test]
fn epay_callback_projection_does_not_persist_signature_or_payer_fields() {
    let params = BTreeMap::from([
        ("trade_no".to_string(), "gateway-1".to_string()),
        ("sign".to_string(), "replayable-signature".to_string()),
        ("buyer_email".to_string(), "payer@example.com".to_string()),
        ("name".to_string(), "private subject".to_string()),
    ]);

    let projection = epay_callback_projection(
        &params,
        "po_1",
        Some("gateway-1"),
        72.0,
        "CNY",
        Some("alipay"),
    );
    assert_eq!(projection["event_id"], "gateway-1");
    assert_eq!(projection["gateway_order_id"], "gateway-1");
    assert_eq!(projection["order_no"], "po_1");
    assert_eq!(projection["payment_channel"], "alipay");
    assert!(projection.get("sign").is_none());

    let encoded = projection.to_string();
    for forbidden in [
        "replayable-signature",
        "buyer_email",
        "payer@example.com",
        "private subject",
    ] {
        assert!(!encoded.contains(forbidden), "persisted {forbidden}");
    }
}

fn test_epay_config(channels: serde_json::Value) -> EpayMerchantConfig {
    EpayMerchantConfig {
        endpoint_url: "https://pay.example.com/submit.php".to_string(),
        callback_base_url: Some("https://aether.example.com".to_string()),
        merchant_id: "1000".to_string(),
        merchant_key: "secret".to_string(),
        pay_currency: "CNY".to_string(),
        usd_exchange_rate: 7.2,
        min_recharge_usd: 1.0,
        channels,
    }
}
