use bigdecimal::{BigDecimal, RoundingMode, ToPrimitive};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{fmt, str::FromStr};

#[cfg(test)]
mod tests;

/// The ledger and reports share eight decimal places, including on the wire.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Usd(i128);

impl Usd {
    pub const ZERO: Self = Self(0);
    pub const UNITS_PER_USD: u64 = 100_000_000;
    const STORAGE_LIMIT: i128 = 100_000_000_000_000_000_000;

    /// Quantize once at the legacy f64 boundary. SQL numeric balances enter via FromStr.
    pub fn from_cost(value: f64) -> Option<Self> {
        Self::from_price(value, 1.0)
    }

    pub fn from_price(base: f64, multiplier: f64) -> Option<Self> {
        if base < 0.0 || multiplier < 0.0 {
            return None;
        }
        Self::round_product(base, multiplier)?.in_storage_range()
    }

    fn round_product(base: f64, multiplier: f64) -> Option<Self> {
        let scaled = base * multiplier * Self::UNITS_PER_USD as f64;
        if !scaled.is_finite() {
            return None;
        }
        // Both numbers cross a JSON decimal boundary. Account for conversion
        // and the two multiplications before relying on binary rounding.
        let half_distance = (scaled.fract().abs() - 0.5).abs();
        if half_distance > scaled.abs() * (8.0 * f64::EPSILON) {
            return Some(Self(scaled.round() as i128));
        }
        Self::decimal_product(base, multiplier)
    }

    #[cold]
    fn decimal_product(base: f64, multiplier: f64) -> Option<Self> {
        // The decimal representations are the input to PostgreSQL NUMERIC.
        // Round once after multiplication, with midpoint ties away from zero.
        let decimal = |n: f64| n.to_string().parse::<BigDecimal>().ok();
        let amount = decimal(base)? * decimal(multiplier)?;
        let (units, _) = amount
            .with_scale_round(8, RoundingMode::HalfUp)
            .into_bigint_and_scale();
        units.to_i128().map(Self)
    }

    pub fn nonnegative_units(self) -> Option<u64> {
        self.0.try_into().ok()
    }

    /// Individual wallet and ledger columns use NUMERIC(20,8). Aggregates may be larger.
    pub fn in_storage_range(self) -> Option<Self> {
        (self.0.unsigned_abs() < Self::STORAGE_LIMIT as u128).then_some(self)
    }

    pub fn as_f64(self) -> f64 {
        if self.0.unsigned_abs() <= (1 << f64::MANTISSA_DIGITS) {
            return self.0 as f64 / Self::UNITS_PER_USD as f64;
        }
        // Avoid rounding large integer units before division. PostgreSQL
        // converts the complete NUMERIC on replay, so do the same here.
        self.to_string()
            .parse()
            .expect("fixed-point USD is a finite decimal")
    }

    pub fn checked_add(self, other: Self) -> Option<Self> {
        self.0.checked_add(other.0).map(Self)
    }

    pub fn divide_truncating(self, divisor: i128) -> Option<Self> {
        self.0.checked_div(divisor).map(Self)
    }

    pub fn from_storage(value: f64) -> Option<Self> {
        Self::round_product(value, 1.0)
    }

    pub fn budget(value: &str) -> Result<Self, &'static str> {
        let amount = value.parse::<Self>()?;
        if amount <= Self::ZERO || amount.0 >= Self::STORAGE_LIMIT {
            return Err("budget must be a positive USD amount below 1 trillion");
        }
        Ok(amount)
    }

    pub fn checked_sum(mut values: impl Iterator<Item = Self>) -> Option<Self> {
        values.try_fold(Self::ZERO, |sum, value| sum.checked_add(value))
    }

    pub fn difference(self, other: Self) -> Option<Self> {
        self.0.checked_sub(other.0).map(Self)
    }

    // Round only once, after multiplication. The residual stays with the unit-price effect.
    pub fn scaled(self, multiplier: i128, divisor: i128) -> Option<Self> {
        if divisor <= 0 {
            return None;
        }
        let product = self.0.checked_mul(multiplier)?;
        let adjustment = (divisor / 2) * product.signum();
        Some(Self(product.checked_add(adjustment)? / divisor))
    }
}

impl FromStr for Usd {
    type Err = &'static str;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let error = "invalid USD decimal";
        let digits = s.strip_prefix('-').unwrap_or(s);
        let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        if whole.is_empty()
            || whole.len() > 29
            || fraction.len() > 8
            || s.ends_with('.')
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|b| b.is_ascii_digit())
        {
            return Err(error);
        }
        let whole = whole.parse::<i128>().map_err(|_| error)?;
        let tail = fraction.bytes().fold(0_i128, |digits, digit| {
            digits * 10 + i128::from(digit - b'0')
        });
        let units =
            whole * i128::from(Self::UNITS_PER_USD) + tail * 10_i128.pow(8 - fraction.len() as u32);
        Ok(Self(if s.starts_with('-') { -units } else { units }))
    }
}
impl fmt::Display for Usd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let units = self.0.unsigned_abs();
        write!(
            f,
            "{}{}.{:08}",
            if self.0 < 0 { "-" } else { "" },
            units / 100_000_000,
            units % 100_000_000
        )
    }
}
impl Serialize for Usd {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}
impl<'de> Deserialize<'de> for Usd {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// Quantize legacy stored balances and upstream quotas with identical precision.
pub fn quantize_money(value: f64) -> f64 {
    Usd::from_storage(value).map(Usd::as_f64).unwrap_or(value)
}
