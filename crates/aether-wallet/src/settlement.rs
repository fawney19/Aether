//! Determine every debit before emitting any ledger rows. The caller owns locks,
//! the idempotency boundary, and persistence of the complete result.
use crate::WalletLimitMode;
use aether_money::Usd;

#[derive(Clone, Copy, Debug, thiserror::Error, PartialEq, Eq)]
pub enum SettlementError {
    #[error("wallet financial state is invalid for usage settlement")]
    InvalidWallet,
    #[error("daily quota amount is invalid for usage settlement")]
    InvalidQuota,
    #[error("settlement amount exceeds the supported range")]
    InvalidCost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalletBalance {
    pub recharge: Usd,
    pub gift: Usd,
    pub consumed: Usd,
    pub mode: WalletLimitMode,
}

impl WalletBalance {
    pub fn validate(self) -> Result<Self, SettlementError> {
        if self.gift < Usd::ZERO
            || self.consumed < Usd::ZERO
            || [self.recharge, self.gift, self.consumed]
                .into_iter()
                .any(|value| value.in_storage_range().is_none())
        {
            return Err(SettlementError::InvalidWallet);
        }
        Ok(self)
    }

    pub fn from_values(
        recharge: f64,
        gift: f64,
        consumed: f64,
        mode: WalletLimitMode,
    ) -> Result<Self, SettlementError> {
        let amount = |value| Usd::from_storage(value).ok_or(SettlementError::InvalidWallet);
        if gift < 0.0 || consumed < 0.0 {
            return Err(SettlementError::InvalidWallet);
        }
        Self {
            recharge: amount(recharge)?,
            gift: amount(gift)?,
            consumed: amount(consumed)?,
            mode,
        }
        .validate()
    }

    pub fn total(self) -> Result<Usd, SettlementError> {
        self.recharge
            .checked_add(self.gift)
            .and_then(Usd::in_storage_range)
            .ok_or(SettlementError::InvalidWallet)
    }

    /// An already-admitted finite request can exceed its estimate. Charge recharge
    /// first, then gifts, and record any remaining debt against recharge only.
    pub fn settle(self, charge: Usd) -> Result<WalletChange, SettlementError> {
        let before = self.validate()?;
        if charge < Usd::ZERO || charge.in_storage_range().is_none() {
            return Err(SettlementError::InvalidCost);
        }
        let mut after = before;
        let mut debit = WalletDebit::default();
        after.consumed = before
            .consumed
            .checked_add(charge)
            .ok_or(SettlementError::InvalidWallet)?;
        if self.mode == WalletLimitMode::Finite {
            debit.recharge = before.recharge.max(Usd::ZERO).min(charge);
            let remaining = subtract(charge, debit.recharge)?;
            debit.gift = before.gift.min(remaining);
            debit.overdraft = subtract(remaining, debit.gift)?;
            after.recharge = subtract(subtract(before.recharge, debit.recharge)?, debit.overdraft)?;
            after.gift = subtract(before.gift, debit.gift)?;
        }
        before.total()?;
        after.validate()?.total()?;
        Ok(WalletChange {
            before,
            after,
            consumed: charge,
            debit,
        })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WalletDebit {
    pub recharge: Usd,
    pub gift: Usd,
    pub overdraft: Usd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalletChange {
    pub before: WalletBalance,
    pub after: WalletBalance,
    pub consumed: Usd,
    pub debit: WalletDebit,
}

impl WalletChange {
    pub fn debited(self) -> Usd {
        match self.before.mode {
            WalletLimitMode::Finite => self.consumed,
            WalletLimitMode::Unlimited => Usd::ZERO,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuotaBalance {
    pub limit: Usd,
    pub used: Usd,
}

impl QuotaBalance {
    pub fn remaining(self) -> Result<Usd, SettlementError> {
        if self.limit <= Usd::ZERO
            || self.limit.in_storage_range().is_none()
            || self.used < Usd::ZERO
        {
            return Err(SettlementError::InvalidQuota);
        }
        subtract(self.limit, self.used.min(self.limit))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuotaDebit {
    pub index: usize,
    pub amount: Usd,
    pub before: Usd,
    pub after: Usd,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotaAllocation {
    pub covered: Usd,
    pub remaining_charge: Usd,
    pub debits: Vec<QuotaDebit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalletCoverage {
    Unavailable,
    Limited(Usd),
    Admitted,
    Unlimited,
}

impl WalletCoverage {
    pub fn for_settlement(wallet: Option<&WalletBalance>) -> Self {
        match wallet.map(|wallet| wallet.mode) {
            None => Self::Unavailable,
            Some(WalletLimitMode::Unlimited) => Self::Unlimited,
            Some(WalletLimitMode::Finite) => Self::Admitted,
        }
    }

    fn can_cover(self, amount: Usd) -> bool {
        match self {
            Self::Unavailable => amount == Usd::ZERO,
            Self::Limited(available) => amount <= available,
            Self::Admitted | Self::Unlimited => true,
        }
    }
}

/// Grants are in expiry order. None is an all-or-nothing quota rejection.
/// No active grant means ordinary wallet payment. Unlimited wallets may record
/// consumption after quota runs out without debiting the user's balance.
pub fn allocate_quota(
    charge: Usd,
    grants: &[QuotaBalance],
    allow_wallet_overage: bool,
    wallet: WalletCoverage,
) -> Result<Option<QuotaAllocation>, SettlementError> {
    if charge < Usd::ZERO || charge.in_storage_range().is_none() {
        return Err(SettlementError::InvalidCost);
    }
    let mut remaining = charge;
    let mut debits = Vec::new();
    for (index, grant) in grants.iter().enumerate() {
        if remaining == Usd::ZERO {
            break;
        }
        let before = grant.remaining()?;
        let amount = before.min(remaining);
        if amount == Usd::ZERO {
            continue;
        }
        debits.push(QuotaDebit {
            index,
            before,
            amount,
            after: subtract(before, amount)?,
        });
        remaining = subtract(remaining, amount)?;
    }
    if remaining > Usd::ZERO
        && ((!grants.is_empty() && !allow_wallet_overage && wallet != WalletCoverage::Unlimited)
            || !wallet.can_cover(remaining))
    {
        return Ok(None);
    }
    Ok(Some(QuotaAllocation {
        covered: subtract(charge, remaining)?,
        remaining_charge: remaining,
        debits,
    }))
}

fn subtract(left: Usd, right: Usd) -> Result<Usd, SettlementError> {
    left.difference(right).ok_or(SettlementError::InvalidCost)
}

#[cfg(test)]
mod tests;
