use super::{
    effective_payment_exchange_rate, normalize_payment_currency, stripe_amount_to_major,
    stripe_amount_to_minor,
};

#[test]
fn payment_currency_is_trimmed_uppercased_and_bounded_to_ascii_three_letters() {
    assert_eq!(
        normalize_payment_currency(" cny ", "pay_currency"),
        Ok("CNY".to_string())
    );
    for value in ["CN", "CNYY", "C1Y", "人民币", ""] {
        assert!(
            normalize_payment_currency(value, "pay_currency").is_err(),
            "invalid currency should be rejected: {value}"
        );
    }
}

#[test]
fn usd_uses_unit_effective_exchange_rate() {
    assert_eq!(effective_payment_exchange_rate(" usd ", 7.2), Ok(1.0));
    assert_eq!(effective_payment_exchange_rate("CNY", 7.2), Ok(7.2));
    assert!(effective_payment_exchange_rate("USD", f64::NAN).is_err());
    assert!(effective_payment_exchange_rate("CN", 7.2).is_err());
}

#[test]
fn stripe_amounts_handle_zero_two_and_three_decimal_currencies() {
    assert_eq!(stripe_amount_to_minor(1234.0, "JPY"), Some(1234));
    assert_eq!(stripe_amount_to_major(1234, "jpy"), 1234.0);

    assert_eq!(stripe_amount_to_minor(12.34, "USD"), Some(1234));
    assert_eq!(stripe_amount_to_major(1234, "usd"), 12.34);

    assert_eq!(stripe_amount_to_minor(1.234, "KWD"), Some(1234));
    assert_eq!(stripe_amount_to_major(1234, "kwd"), 1.234);
}

#[test]
fn stripe_minor_amount_rejects_invalid_or_overflowing_values() {
    assert_eq!(stripe_amount_to_minor(f64::NAN, "usd"), None);
    assert_eq!(stripe_amount_to_minor(0.0, "usd"), None);
    assert_eq!(stripe_amount_to_minor(f64::MAX, "kwd"), None);
}
