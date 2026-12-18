//! Legacy f64 helpers. New settlement code uses aether_wallet directly.
pub const SETTLEMENT_EPSILON_USD: f64 = 0.000_000_01;

#[derive(Debug, Clone, Copy)]
pub struct WalletDebitPlan {
    pub recharge_deduction: f64,
    pub gift_deduction: f64,
    pub recharge_overdraft: f64,
}

impl WalletDebitPlan {
    pub fn after_balances(self, recharge_balance: f64, gift_balance: f64) -> (f64, f64) {
        (
            recharge_balance - self.recharge_deduction - self.recharge_overdraft,
            gift_balance - self.gift_deduction,
        )
    }
}

pub fn finite_wallet_available_usd(recharge_balance: f64, gift_balance: f64) -> f64 {
    recharge_balance.max(0.0) + gift_balance.max(0.0)
}

/// Reject corrupted or overflowing financial values before usage settlement mutates a wallet.
/// Recharge balances may legitimately be negative after an admitted request settles, but gift
/// balances and cumulative consumption may not be negative. Derived totals must remain finite so
/// persisted `NaN`/infinity values cannot turn a finite wallet into an implicit unlimited wallet.
pub fn validate_wallet_settlement_values(
    recharge_balance: f64,
    gift_balance: f64,
    total_consumed: f64,
    additional_consumed: f64,
) -> Result<(), crate::DataLayerError> {
    let charge = aether_billing_pricing::Usd::from_cost(additional_consumed).ok_or_else(|| {
        crate::DataLayerError::UnexpectedValue(
            aether_wallet::SettlementError::InvalidWallet.to_string(),
        )
    })?;
    aether_wallet::WalletBalance::from_values(
        recharge_balance,
        gift_balance,
        total_consumed,
        aether_wallet::WalletLimitMode::Finite,
    )
    .and_then(|wallet| wallet.settle(charge))
    .map(|_| ())
    .map_err(|error| crate::DataLayerError::UnexpectedValue(error.to_string()))
}

pub fn plan_finite_wallet_debit(
    recharge_balance: f64,
    gift_balance: f64,
    requested_usd: f64,
) -> WalletDebitPlan {
    // Compatibility API for older callers. All writes use WalletBalance::settle.
    let zeros = WalletDebitPlan {
        recharge_deduction: 0.0,
        gift_deduction: 0.0,
        recharge_overdraft: 0.0,
    };
    let Some(charge) = aether_billing_pricing::Usd::from_cost(requested_usd.max(0.0)) else {
        return zeros;
    };
    let Ok(change) = aether_wallet::WalletBalance::from_values(
        recharge_balance,
        gift_balance,
        0.0,
        aether_wallet::WalletLimitMode::Finite,
    )
    .and_then(|balance| balance.settle(charge)) else {
        return zeros;
    };
    WalletDebitPlan {
        recharge_deduction: change.debit.recharge.as_f64(),
        gift_deduction: change.debit.gift.as_f64(),
        recharge_overdraft: change.debit.overdraft.as_f64(),
    }
}
