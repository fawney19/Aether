use crate::{
    quantize_money, WalletAccessDecision, WalletAccessFailure, WalletLimitMode, WalletStatus,
};

/// Only numeric fields and flags are needed on the request path.
#[derive(Clone, Copy, Debug)]
pub struct WalletFunds {
    pub recharge: f64,
    pub gift: f64,
    pub mode: WalletLimitMode,
    pub status: WalletStatus,
}

#[derive(Clone, Copy, Debug)]
pub struct DailyAllowance {
    pub remaining_usd: f64,
    pub allow_wallet_overage: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Funding {
    pub wallet: Option<WalletFunds>,
    pub daily: Option<DailyAllowance>,
}

impl WalletFunds {
    fn active(self) -> bool {
        self.status == WalletStatus::Active
            && self.recharge.is_finite()
            && self.gift.is_finite()
            && self.gift >= 0.0
            && (self.recharge + self.gift).is_finite()
    }

    fn available(self) -> Option<f64> {
        if !self.active() || self.recharge < 0.0 {
            return Some(0.0);
        }
        match self.mode {
            WalletLimitMode::Unlimited => None,
            WalletLimitMode::Finite => Some(quantize_money(self.recharge + self.gift)),
        }
    }

    pub fn access(self) -> WalletAccessDecision {
        let remaining = if self.recharge < 0.0 {
            Some(quantize_money(self.recharge))
        } else if self.mode == WalletLimitMode::Unlimited {
            None
        } else {
            Some(quantize_money(self.recharge + self.gift))
        };
        if !self.active() || remaining.is_some_and(|amount| !amount.is_finite()) {
            return WalletAccessDecision::wallet_unavailable(
                remaining.filter(|amount| amount.is_finite()),
            );
        }
        if remaining.is_some_and(|amount| amount <= 0.0) {
            return WalletAccessDecision::balance_denied(remaining);
        }
        WalletAccessDecision::allowed(remaining)
    }

    /// Recovery from a plan limit requires an active wallet with its own capacity.
    pub fn can_fund_fallback(self, estimate_usd: Option<f64>) -> bool {
        let decision = self.access();
        decision.allowed
            && decision
                .remaining
                .is_none_or(|available| insufficient_balance(available, estimate_usd).is_none())
    }
}

impl Funding {
    pub fn access(self) -> WalletAccessDecision {
        let Some(wallet) = self.wallet else {
            return WalletAccessDecision::wallet_unavailable(None);
        };
        let decision = wallet.access();
        let Some(daily) = self.daily else {
            return decision;
        };
        let remaining = daily.remaining_usd;
        if !remaining.is_finite() {
            return WalletAccessDecision::wallet_unavailable(None);
        }
        if decision.failure == Some(WalletAccessFailure::BalanceDenied) && remaining > 0.0 {
            return WalletAccessDecision::allowed(Some(remaining));
        }
        if wallet.mode != WalletLimitMode::Unlimited
            && decision.allowed
            && !daily.allow_wallet_overage
            && remaining <= 0.0
        {
            return WalletAccessDecision::balance_denied(Some(0.0));
        }
        decision
    }

    /// None means no finite bound (an unlimited wallet or a disabled wallet reader).
    /// A wallet-only retry must positively establish that a wallet exists.
    pub fn capacity_usd(self, wallet_only: bool) -> Option<f64> {
        let available = match self.wallet {
            Some(wallet) => wallet.available()?,
            None if !wallet_only && self.daily.is_none() => return None,
            None => 0.0,
        };
        if wallet_only {
            return Some(available);
        }
        let Some(daily) = self.daily else {
            return Some(available);
        };
        if !daily.remaining_usd.is_finite() {
            return Some(0.0);
        }
        let remaining = daily.remaining_usd.max(0.0);
        Some(if daily.allow_wallet_overage {
            quantize_money(remaining + available)
        } else {
            remaining
        })
    }
}

/// Unknown upper bounds can proceed only with positive capacity. A known
/// free request still passes the capacity check after pricing validation.
pub fn insufficient_balance(available: f64, estimate: Option<f64>) -> Option<f64> {
    if !available.is_finite() || available < 0.0 {
        return Some(0.0);
    }
    match estimate {
        Some(cost)
            if cost.is_finite()
                && cost >= 0.0
                && quantize_money(cost) <= quantize_money(available) =>
        {
            None
        }
        None if available > 0.0 => None,
        _ => Some(available),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn funding(balance: f64, remaining_usd: f64, allow_wallet_overage: bool) -> Funding {
        Funding {
            wallet: Some(WalletFunds {
                recharge: balance,
                gift: 1.0,
                mode: WalletLimitMode::Finite,
                status: WalletStatus::Active,
            }),
            daily: Some(DailyAllowance {
                remaining_usd,
                allow_wallet_overage,
            }),
        }
    }

    #[test]
    fn daily_funds_and_wallet_only_retries_are_distinct() {
        let locked = funding(2.0, 4.0, false);
        assert_eq!(locked.capacity_usd(false), Some(4.0));
        assert_eq!(locked.capacity_usd(true), Some(3.0));
        assert_eq!(funding(2.0, 4.0, true).capacity_usd(false), Some(7.0));
        assert!(!funding(2.0, 0.0, false).access().allowed);
        assert!(funding(2.0, 0.0, true).access().allowed);
        assert_eq!(Funding::default().capacity_usd(true), Some(0.0));
        assert!(!Funding::default().access().allowed);
    }

    #[test]
    fn debt_cannot_be_offset_by_gifts_during_wallet_fallback() {
        let funds = funding(-0.1, 4.0, true);
        assert!(funds.access().allowed);
        assert_eq!(funds.capacity_usd(false), Some(4.0));
        assert_eq!(funds.capacity_usd(true), Some(0.0));
        assert!(!funds.wallet.unwrap().can_fund_fallback(Some(0.5)));
    }

    #[test]
    fn unlimited_requires_active_wallet_and_valid_funds() {
        let mut funds = funding(0.0, 0.0, false);
        funds.wallet.as_mut().unwrap().mode = WalletLimitMode::Unlimited;
        assert!(funds.access().allowed);
        assert_eq!(funds.capacity_usd(false), None);
        funds.wallet.as_mut().unwrap().status = WalletStatus::Inactive;
        assert!(!funds.access().allowed);
        assert_eq!(funds.capacity_usd(true), Some(0.0));
        for bad in [f64::INFINITY, f64::NAN, f64::NEG_INFINITY] {
            assert!(!funding(bad, 3.0, true).access().allowed);
        }
    }

    #[test]
    fn one_storage_unit_is_real_capacity_and_never_a_free_overage() {
        assert_eq!(insufficient_balance(0.0, Some(0.0)), None);
        assert_eq!(insufficient_balance(0.0, None), Some(0.0));
        assert_eq!(insufficient_balance(0.0, Some(0.00000001)), Some(0.0));
        assert_eq!(insufficient_balance(0.00000001, Some(0.00000001)), None);
        assert_eq!(insufficient_balance(0.3, Some(0.1 + 0.2)), None);
        assert_eq!(insufficient_balance(1.0, Some(f64::NAN)), Some(1.0));
    }
}
