/// Normalize a payment currency at an external payment boundary.
///
/// Payment-order storage uses a three-character ISO-style code.  Keep the
/// boundary deliberately narrow so values cannot be truncated differently by
/// the individual database adapters or payment providers.
pub(crate) fn normalize_payment_currency(value: &str, field: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.len() != 3 || !trimmed.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return Err(format!("{field} must be a 3-letter currency code"));
    }
    Ok(trimmed.to_ascii_uppercase())
}

/// Return the exchange rate that should be persisted and used for settlement.
/// USD is already the canonical accounting currency, so a configured
/// conversion rate (often the CNY default) must never be applied to USD
/// checkouts.
pub(crate) fn effective_payment_exchange_rate(
    pay_currency: &str,
    configured_rate: f64,
) -> Result<f64, String> {
    let currency = normalize_payment_currency(pay_currency, "pay_currency")?;
    if !configured_rate.is_finite() || configured_rate <= 0.0 {
        return Err("usd_exchange_rate must be finite and positive".to_string());
    }
    Ok(if currency == "USD" {
        1.0
    } else {
        configured_rate
    })
}

pub(crate) fn stripe_minor_unit_multiplier(currency: &str) -> f64 {
    match currency.trim().to_ascii_lowercase().as_str() {
        "bif" | "clp" | "djf" | "gnf" | "jpy" | "kmf" | "krw" | "mga" | "pyg" | "rwf" | "ugx"
        | "vnd" | "vuv" | "xaf" | "xof" | "xpf" => 1.0,
        "bhd" | "jod" | "kwd" | "omr" | "tnd" => 1_000.0,
        _ => 100.0,
    }
}

pub(crate) fn stripe_amount_to_minor(amount_major: f64, currency: &str) -> Option<i64> {
    let amount_minor = (amount_major * stripe_minor_unit_multiplier(currency)).round();
    if !amount_minor.is_finite() || amount_minor <= 0.0 || amount_minor >= i64::MAX as f64 {
        return None;
    }
    Some(amount_minor as i64)
}

pub(crate) fn stripe_amount_to_major(amount_minor: i64, currency: &str) -> f64 {
    amount_minor as f64 / stripe_minor_unit_multiplier(currency)
}

#[cfg(test)]
mod tests;
