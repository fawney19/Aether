use super::*;
use chrono::{Days, Utc};
fn calendar(day: &str, zone: &str) -> Calendar {
    Calendar::new(day, zone, "2027-02-01T00:00:00Z".parse().unwrap()).unwrap()
}
fn total(amount: &str, n: u64) -> Totals {
    Totals {
        requests: n,
        settled: n,
        priced: n,
        billable: Some(amount.parse().unwrap()),
        ..Default::default()
    }
}
fn input() -> DailyQuery {
    DailyQuery {
        calendar: calendar("2026-12-13", "Asia/Shanghai"),
        scope: Scope::Installation,
        group_by: Breakdown::Project,
    }
}
#[test]
fn usd_preserves_decimal_precision() {
    for v in [
        "123.45678901",
        "-0.00000001",
        "0.00000000",
        "100000000000.00000008",
    ] {
        assert_eq!(serde_json::to_value(v.parse::<Usd>().unwrap()).unwrap(), v);
    }
    for v in [
        "2e4",
        "10.000000001",
        "0.0",
        "-2",
        "0.",
        "NaN",
        "1000000000000",
        "   9",
    ] {
        assert!(Usd::budget(v).is_err());
    }
}
#[test]
fn calendar_uses_closed_local_days() {
    for (date, hours) in [("2026-03-08", 23), ("2026-11-01", 25)] {
        let c = calendar(date, "America/New_York");
        assert_eq!((c.until - c.start).num_hours(), hours);
    }
    let mut q = input();
    q.calendar = calendar("2018-11-04", "America/Sao_Paulo");
    let result = daily_report(&q, DailySnapshot::default());
    assert_eq!(result.from.to_rfc3339(), "2018-11-04T03:00:00+00:00");
    assert_eq!(result.until.to_rfc3339(), "2018-11-05T02:00:00+00:00");
    let now = "2026-12-13T16:05:00Z"
        .parse::<chrono::DateTime<Utc>>()
        .unwrap();
    assert!(Calendar::new("2026-12-14", "Asia/Shanghai", now).is_err());
    assert!(Calendar::new("2026-12-13", "Asia/Shanghai", now).is_ok());
    assert!(Calendar::new("2026-12-13", "UTC", now).is_err());
    assert!(Calendar::new("2026-12-12", "Bad/zone", now).is_err());
}
#[test]
fn budget_and_volume_effect_reconcile() {
    let q = input();
    let mut s = DailySnapshot {
        budget: Some("10000".parse().unwrap()),
        ..Default::default()
    };
    for (i, amount) in [
        290, 310, 300, 315, 315, 270, 280, 310, 325, 330, 340, 360, 450,
    ]
    .iter()
    .enumerate()
    {
        s.days.insert(
            q.calendar.month + Days::new(i as u64),
            total(&amount.to_string(), 1),
        );
    }
    s.groups.push(Group {
        current: total("260", 10000),
        previous: total("180", 9000),
        ..Default::default()
    });
    let report = daily_report(&q, s);
    let entry = report.groups[0].change.as_ref().unwrap();
    assert_eq!(entry.volume.unwrap().to_string(), "20.00000000");
    assert_eq!(entry.per_request.unwrap().to_string(), "60.00000000");
    assert_eq!(report.budget.spent.unwrap().to_string(), "4195.00000000");
    assert_eq!(
        report.budget.daily_allowance.unwrap().to_string(),
        "322.50000000"
    );
    assert_eq!(
        report.budget.projected_excess.unwrap().to_string(),
        "353.57142857"
    );
    assert_eq!(report.change.unwrap().delta.to_string(), "90.00000000");
}
#[test]
fn gaps_and_unsettled_fees_suppress_forecast_and_comparison() {
    let q = input();
    for gap in [true, false] {
        let mut s = DailySnapshot::default();
        s.days.insert(q.calendar.day, total("17", 8));
        if gap {
            s.gaps.insert(q.calendar.day);
        } else {
            s.days.get_mut(&q.calendar.day).unwrap().priced = 7;
        }
        let r = daily_report(&q, s);
        assert!(!r.budget.complete && r.budget.forecast.is_none() && r.change.is_none());
    }
}
#[test]
fn compares_funding_only_for_fully_allocated_days() {
    let q = input();
    let snapshot = |allocated| {
        let mut s = DailySnapshot::default();
        for (day, amount, gift, paid) in [
            (q.calendar.day.pred_opt().unwrap(), "10", "1", "9"),
            (q.calendar.day, "15", "5", "10"),
        ] {
            s.days.insert(
                day,
                Totals {
                    allocated: if day == q.calendar.day { 1 } else { allocated },
                    gift: Some(gift.parse().unwrap()),
                    recharge: Some(paid.parse().unwrap()),
                    ..total(amount, 1)
                },
            );
        }
        s
    };
    let report = daily_report(&q, snapshot(1));
    assert_eq!(report.change.unwrap().delta.to_string(), "5.00000000");
    let change = report.allocation_change.unwrap();
    assert_eq!(change.recharge.unwrap().to_string(), "1.00000000");
    assert_eq!(change.gift.unwrap().to_string(), "4.00000000");
    assert!(change.quota.is_none());
    let incomplete = daily_report(&q, snapshot(0));
    assert!(incomplete.change.is_some());
    assert!(incomplete.allocation_change.is_none());
}

#[test]
fn empty_void_and_new_are_distinct() {
    let q = input();
    let mut s = DailySnapshot::default();
    s.days.insert(
        q.calendar.day,
        Totals {
            requests: 1,
            voided: 1,
            ..Default::default()
        },
    );
    let r = daily_report(&q, s);
    let change = r.change.unwrap();
    assert_eq!(change.delta, Usd::ZERO);
    assert!(change.volume.is_none());
    assert!(r.series.last().unwrap().complete);
}
#[test]
fn personal_reports_do_not_serialize_admin_labels() {
    let mut q = input();
    q.scope = Scope::Personal("u1".into());
    assert!(q.validate().is_err());
    q.group_by = Breakdown::ApiKey;
    assert!(q.validate().is_ok());
    let r = daily_report(
        &q,
        DailySnapshot {
            groups: vec![Group {
                project: Some("finance".into()),
                department: Some("data".into()),
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    let payload = serde_json::to_string(&r).unwrap();
    assert!(!payload.contains("finance") && !payload.contains("department"));
    assert!(Breakdown::parse(Some("member"), true).is_err());
}
#[test]
fn excludes_current_day_and_previous_month_from_actuals() {
    let q = DailyQuery {
        calendar: calendar("2026-12-01", "UTC"),
        ..input()
    };
    let mut s = DailySnapshot::default();
    for day in 0..7 {
        s.days
            .insert(q.calendar.day - Days::new(day), total("10", 1));
    }
    let report = daily_report(&q, s);
    assert_eq!(report.budget.spent.unwrap().to_string(), "10.00000000");
    assert_eq!(report.budget.forecast.unwrap().to_string(), "310.00000000");
}
#[test]
fn assignment_and_budget_are_validated() {
    assert!(BudgetChange::new("2026-01", Scope::Installation, Some("12.50")).is_ok());
    assert!(BudgetChange::new("2026-13", Scope::Installation, None).is_err());
    assert!(Assignment {
        api_key_id: "key1".into(),
        project: Some(" ".into()),
        department: None
    }
    .validate()
    .is_err());
}
