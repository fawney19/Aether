use super::{precise_admin_stats_time_range, resolve_precise_time_bounds};

#[test]
fn precise_stats_range_preserves_subday_bounds_and_timezone_labels() {
    let query = "from=2026-09-01T23:45:00Z&to=2026-09-02T00:15:00Z&timezone=Asia%2FShanghai";
    let (from, to) = resolve_precise_time_bounds(Some(query)).unwrap().unwrap();
    assert_eq!(to - from, 30 * 60);
    let range = precise_admin_stats_time_range(Some(query), from, to).unwrap();
    assert_eq!(range.start_date.to_string(), "2026-09-02");
    assert_eq!(range.end_date.to_string(), "2026-09-02");
    assert_eq!(range.tz_offset_minutes, 480);
}

#[test]
fn precise_stats_range_rejects_mixed_legacy_presets() {
    let query = "from=2026-09-01T00:00:00Z&to=2026-09-02T00:00:00Z&preset=today";
    assert!(resolve_precise_time_bounds(Some(query)).is_err());
}
