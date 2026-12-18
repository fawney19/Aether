use super::generic_payment_callback_method_allowed;

#[test]
fn generic_hmac_callback_excludes_official_direct_providers() {
    for provider in ["alipay", "ALIPAY", " wxpay ", "Stripe", "epay"] {
        assert!(!generic_payment_callback_method_allowed(provider));
    }
    for payment_method in ["manual", "wechat"] {
        assert!(generic_payment_callback_method_allowed(payment_method));
    }
}
