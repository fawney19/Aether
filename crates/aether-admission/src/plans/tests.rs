use super::*;
use serde_json::json;

fn at(date: &str) -> u64 {
    date.parse::<chrono::DateTime<Utc>>().unwrap().timestamp() as u64
}

#[test]
fn calendar_windows_follow_real_day_lengths_and_share_endpoints() {
    for (zone, date, hours) in [
        ("America/New_York", "2024-03-10T12:00:00Z", 23),
        ("America/New_York", "2024-11-03T12:00:00Z", 25),
        ("America/Santiago", "2024-09-08T12:00:00Z", 23),
        ("Pacific/Apia", "2011-12-29T12:00:00Z", 24),
    ] {
        let window = |now| calendar_bounds(now, Some(zone), CalendarWindow::Day, 1).unwrap();
        let t = at(date);
        let (start, end, retry, _) = window(t);
        assert!(start <= t && t < end, "{zone}");
        assert_eq!(end - start, hours * 3600, "{zone}");
        assert_eq!(retry, end - t);
        assert_eq!(window(start - 1).1, start);
        assert_eq!(window(end).0, end);
    }
    assert!(calendar_bounds(u64::MAX, None, CalendarWindow::Month, 1).is_err());
}

#[test]
fn compiled_rules_freeze_the_application_zone_and_never_outlive_the_next_boundary() {
    let daily = json!([{
        "type":"usage_policy",
        "rules":[
            {"metric":"request_count","window":{"kind":"calendar_day"},"limit":10},
            {"metric":"actual_cost_usd","window":{"kind":"calendar_day"},"limit":1.5}
        ]
    }]);
    let now = at("2024-11-03T12:00:00Z");
    let current = Entitlement {
        id: "current",
        active: true,
        starts_at_unix_secs: now - 10,
        expires_at_unix_secs: now + 120,
        entitlements_snapshot: &daily,
    };
    let future = Entitlement {
        id: "future",
        starts_at_unix_secs: now + 60,
        expires_at_unix_secs: now + 300,
        ..current
    };
    let inactive = Entitlement {
        id: "inactive",
        active: false,
        expires_at_unix_secs: now + 1,
        ..current
    };
    let policy = |t| {
        compile_effective_policy([current, future, inactive], chrono_tz::America::New_York, t)
            .unwrap()
    };
    assert_eq!(policy(now).valid_until_unix_secs, Some(now + 60));
    assert_eq!(policy(now + 60).valid_until_unix_secs, Some(now + 120));
    assert_eq!(policy(now + 120).valid_until_unix_secs, Some(now + 300));
    assert_eq!(policy(now + 300), EffectivePlanUsagePolicy::default());
    let compiled = policy(now);
    let request = durable_request_rule(&compiled.request_rules[0], now).unwrap();
    let cost = runtime_cost_rule(&compiled.cost_rules[0], now).unwrap();
    assert_eq!(
        request.window.starts_at_unix_secs,
        at("2024-11-03T04:00:00Z")
    );
    assert_eq!(request.window.ends_at_unix_secs, at("2024-11-04T05:00:00Z"));
    assert_eq!(
        request.window.starts_at_unix_secs,
        cost.window.starts_at_unix_secs
    );
    assert_eq!(
        request.window.ends_at_unix_secs,
        cost.window.ends_at_unix_secs
    );
    assert_eq!(cost.window.limit_cost_units, 150_000_000);
}
