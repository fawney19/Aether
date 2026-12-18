use super::*;

#[test]
fn legacy_large_amounts_match_conversion_of_the_complete_decimal() {
    for value in [
        "90071992.54740993",
        "-90071992.54740993",
        "999999999999.99999999",
    ] {
        let amount = value.parse::<Usd>().unwrap();
        assert_eq!(amount.as_f64(), value.parse::<f64>().unwrap());
        assert_eq!(amount.to_string(), value);
    }
}

#[test]
fn rounds_json_decimal_half_units_once_after_all_factors() {
    for (base, rate, result) in [
        (0.00000003, 0.5, "0.00000002"),
        (0.00000001, 0.5, "0.00000001"),
        (0.00000007, 1.5, "0.00000011"),
        (0.00000005, 0.1, "0.00000001"),
        (0.00000003, 0.49999999999999994, "0.00000001"),
        (0.123456789, 1.5, "0.18518518"),
        (100000000.00000001, 0.5, "50000000.00000001"),
        (f64::MAX, 0.0, "0.00000000"),
    ] {
        assert_eq!(Usd::from_price(base, rate).unwrap().to_string(), result);
    }
    assert_eq!(
        Usd::from_storage(-0.000000015).unwrap().to_string(),
        "-0.00000002"
    );
    for invalid in [-1.0, f64::INFINITY, f64::NAN, 1e12] {
        assert_eq!(Usd::from_cost(invalid), None);
    }
}

#[test]
fn fast_rounding_matches_decimal_product_across_magnitudes() {
    for base in 1..=100 {
        for scale in [1e-12, 1e-8, 0.1, 1e4, 1e7] {
            let value = base as f64 * scale;
            for rate in [0.0, 0.1, 0.25, 0.5, 0.65, 1.0, 1.19999, 1.5, 7.0] {
                assert_eq!(
                    Usd::round_product(value, rate),
                    Usd::decimal_product(value, rate),
                    "{value} * {rate}"
                );
            }
        }
    }
}
