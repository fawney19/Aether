use super::*;
#[test]
fn provider_expense_csv_neutralizes_formulas_and_quotes_fields() {
    assert_eq!(csv_cell("=cmd()"), "\"'=cmd()\"");
    assert_eq!(csv_cell("  @cmd"), "\"'  @cmd\"");
    assert_eq!(csv_cell("\tcmd"), "\"'\tcmd\"");
    assert_eq!(csv_cell("a,\"b\"\nc"), "\"a,\"\"b\"\"\nc\"");
    assert_eq!(csv_cell("12.34"), "\"12.34\"");
}
#[test]
fn provider_expense_dates_require_explicit_timezone_and_nonnegative_epoch() {
    assert_eq!(
        parse_date("2026-09-20T08:00:00+08:00"),
        parse_date("2026-09-20T00:00:00Z")
    );
    assert!(parse_date("2026-09-20").is_err());
    assert!(parse_date("1969-01-01T00:00:00Z").is_err());
}
