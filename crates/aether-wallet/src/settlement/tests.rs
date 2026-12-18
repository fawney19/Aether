use super::*;

fn usd(amount: &str) -> Usd {
    amount.parse().unwrap()
}

fn wallet() -> WalletBalance {
    WalletBalance {
        recharge: usd("0.10"),
        gift: usd("0.20"),
        consumed: usd("0.30"),
        mode: WalletLimitMode::Finite,
    }
}

#[test]
fn storage_precision_and_overdraft_are_conserved() {
    let change = wallet().settle(usd("0.30000001")).unwrap();
    assert_eq!(change.after.recharge, usd("-0.00000001"));
    assert_eq!(change.after.gift, Usd::ZERO);
    assert_eq!(change.after.consumed, usd("0.60000001"));
    assert_eq!(change.debit.recharge, usd("0.1"));
    assert_eq!(change.debit.gift, usd("0.2"));
    assert_eq!(change.debit.overdraft, usd("0.00000001"));
    let next = change.after.settle(usd("0.1")).unwrap();
    assert_eq!(next.after.recharge, usd("-0.10000001"));
    assert_eq!(next.debit.overdraft, usd("0.10"));
}

#[test]
fn unlimited_increments_consumption_without_a_balance_delta() {
    let change = WalletBalance {
        mode: WalletLimitMode::Unlimited,
        ..wallet()
    }
    .settle(usd("4"))
    .unwrap();
    assert_eq!(change.after.total(), change.before.total());
    assert_eq!(change.after.consumed, usd("4.3"));
    assert_eq!(change.debited(), Usd::ZERO);
    assert_eq!(change.consumed, usd("4"));
    assert_eq!(change.debit, WalletDebit::default());
}

#[test]
fn bad_inputs_cannot_be_applied() {
    let max = usd("999999999999.99999999");
    for invalid in [
        WalletBalance {
            consumed: max,
            ..wallet()
        },
        WalletBalance {
            gift: usd("-0.01"),
            ..wallet()
        },
        WalletBalance {
            recharge: max,
            ..wallet()
        },
    ] {
        assert!(invalid.settle(usd("1")).is_err());
    }
    assert!(wallet().settle(usd("-0.01")).is_err());
    assert!(wallet().settle(usd("1000000000000")).is_err());
    assert!(WalletBalance::from_values(0.0, f64::NAN, 1.0, WalletLimitMode::Finite).is_err());
}

#[test]
fn exhausted_grants_do_not_enable_implicit_fallback_or_partial_debit() {
    let grants = [
        QuotaBalance {
            limit: usd("1"),
            used: usd("2"),
        },
        QuotaBalance {
            limit: usd("2.2"),
            used: usd("0.1"),
        },
        QuotaBalance {
            limit: usd("3.1"),
            used: usd("1.1"),
        },
    ];
    let cost = usd("4.10000001");
    for (overage, coverage) in [
        (false, WalletCoverage::Admitted),
        (true, WalletCoverage::Unavailable),
        (true, WalletCoverage::Limited(Usd::ZERO)),
    ] {
        assert_eq!(allocate_quota(cost, &grants, overage, coverage), Ok(None));
    }
    for (overage, coverage) in [
        (false, WalletCoverage::Unlimited),
        (true, WalletCoverage::Admitted),
        (true, WalletCoverage::Limited(usd("0.00000001"))),
    ] {
        let result = allocate_quota(cost, &grants, overage, coverage)
            .unwrap()
            .unwrap();
        assert_eq!(result.covered, usd("4.1"));
        assert_eq!(result.remaining_charge, usd("0.00000001"));
        assert_eq!(result.debits.len(), 2);
        assert_eq!(result.debits[0].index, 1);
        assert_eq!(result.debits[0].amount, usd("2.1"));
        assert_eq!(result.debits[1].index, 2);
        assert_eq!(result.debits[1].amount, usd("2"));
    }
    let from_quota = allocate_quota(usd("2.5"), &grants, false, WalletCoverage::Unavailable)
        .unwrap()
        .unwrap();
    assert_eq!(from_quota.debits[1].after, usd("1.6"));
    assert_eq!(from_quota.remaining_charge, Usd::ZERO);
}

#[test]
fn exact_charge_is_conserved_for_every_source_combination() {
    for cost in 0..100 {
        let charge = Usd::from_cost(cost as f64 * 0.01).unwrap();
        for remaining in 0..70 {
            let grant = QuotaBalance {
                limit: usd("0.70"),
                used: Usd::from_cost(remaining as f64 * 0.01).unwrap(),
            };
            let allocation = allocate_quota(charge, &[grant], true, WalletCoverage::Admitted)
                .unwrap()
                .unwrap();
            let change = wallet().settle(allocation.remaining_charge).unwrap();
            assert_eq!(
                Usd::checked_sum(
                    [
                        allocation.covered,
                        change.debit.recharge,
                        change.debit.gift,
                        change.debit.overdraft
                    ]
                    .into_iter()
                ),
                Some(charge)
            );
            assert_eq!(
                change
                    .before
                    .total()
                    .unwrap()
                    .difference(change.after.total().unwrap()),
                Some(change.debited())
            );
            assert!(change.after.gift >= Usd::ZERO);
        }
    }
}
