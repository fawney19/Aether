use super::*;

fn at(value: &str) -> i64 {
    DateTime::parse_from_rfc3339(value)
        .unwrap()
        .timestamp_micros()
}

#[test]
fn concurrency_integrates_time_instead_of_averaging_event_samples() {
    let start = at("2026-09-19T00:00:00Z");
    let mut history = History::new(start);
    history.change(start, true);
    history.change(start + 10_000_000, true);
    history.change(start + 20_000_000, false);
    history.change(start + 30_000_000, false);
    let value = history.today("UTC", start + 100_000_000).unwrap();
    assert_eq!(value["avg"], 0.4);
    assert_eq!(value["peak"], 2);
    assert_eq!(value["coverage"], "complete");
}

#[test]
fn concurrency_long_request_crosses_minutes_and_local_midnight() {
    let start = at("2026-09-18T15:59:30Z");
    let mut history = History::new(start);
    history.change(start, true);
    let value = history.today("Asia/Shanghai", start + 150_000_000).unwrap();
    assert_eq!(value["avg"], 1.0);
    assert_eq!(value["peak"], 1);
    assert_eq!(value["observed_from"], "2026-09-18T16:00:00Z");
    assert_eq!(value["coverage"], "complete");
    history.change(start + 150_000_000, false);
    let value = history.today("Asia/Shanghai", start + 270_000_000).unwrap();
    assert_eq!(value["avg"], 0.5);
}

#[test]
fn concurrency_restart_only_claims_the_observed_part_of_the_day() {
    let start = at("2026-09-19T12:00:00Z");
    let mut history = History::new(start);
    let value = history.today("UTC", start + 60_000_000).unwrap();
    assert_eq!(value["avg"], 0.0);
    assert_eq!(value["peak"], 0);
    assert_eq!(value["coverage"], "partial");
    assert_eq!(value["observed_from"], "2026-09-19T12:00:00Z");
    assert!(History::new(start).today("UTC", start).unwrap()["avg"].is_null());
    assert!(history.today("not/a/timezone", start).is_err());
}

#[test]
fn concurrency_does_not_carry_yesterdays_peak_into_today() {
    let start = at("2026-09-18T23:59:30Z");
    let mut history = History::new(start);
    history.change(start, true);
    history.change(start, true);
    history.change(start + 20_000_000, false);
    history.change(start + 30_000_000, false);
    let value = history.today("UTC", start + 90_000_000).unwrap();
    assert_eq!(value["avg"], 0.0);
    assert_eq!(value["peak"], 0);
}

#[test]
fn concurrency_handles_dst_and_bounds_memory_after_a_long_idle_gap() {
    let start = at("2026-10-30T00:00:00Z");
    let mut history = History::new(start);
    history.change(start, true);
    let end = at("2026-11-02T04:30:00Z");
    let value = history.today("America/New_York", end).unwrap();
    assert_eq!(value["avg"], 1.0);
    assert_eq!(value["observed_from"], "2026-11-01T04:00:00Z");
    assert_eq!(value["coverage"], "complete");
    assert!(history.minutes.len() <= RETAIN_MINUTES as usize + 1);
}

#[test]
fn concurrency_permit_clones_share_one_lifecycle() {
    let activity = Arc::new(RequestActivity::default());
    let permit = activity.begin().into_admission_permit();
    let background = permit.clone();
    assert_eq!(activity.active(), 1);
    drop(permit);
    assert_eq!(activity.active(), 1);
    drop(background);
    assert_eq!(activity.active(), 0);
}
