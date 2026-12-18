use super::*;

const TEST_PROFILE: GateAutoProfile = GateAutoProfile {
    floor: 10_000,
    cap: 16_384,
    per_cpu: 1024,
    fd_divisor: Some(2),
};

const TEST_CAPACITY: GateAutoCapacity = GateAutoCapacity {
    cpu_parallelism: 12,
    fd_soft_limit: 1_048_576,
};

#[test]
fn request_body_read_timeout_parser_uses_a_finite_default() {
    for value in [None, Some(""), Some("invalid"), Some("-1")] {
        assert_eq!(
            parse_optional_duration_ms(
                value,
                MIN_REQUEST_BODY_READ_TIMEOUT_MS,
                MAX_REQUEST_BODY_READ_TIMEOUT_MS,
            ),
            Some(Duration::from_millis(DEFAULT_REQUEST_BODY_READ_TIMEOUT_MS)),
        );
    }
}

#[test]
fn request_body_read_timeout_parser_only_disables_explicit_zero() {
    for value in ["0", " 0 "] {
        assert_eq!(
            parse_optional_duration_ms(
                Some(value),
                MIN_REQUEST_BODY_READ_TIMEOUT_MS,
                MAX_REQUEST_BODY_READ_TIMEOUT_MS,
            ),
            None,
            "{value:?} should disable the optional timeout"
        );
    }
}

#[test]
fn request_body_read_timeout_parser_clamps_nonzero_values() {
    assert_eq!(
        parse_optional_duration_ms(
            Some("1"),
            MIN_REQUEST_BODY_READ_TIMEOUT_MS,
            MAX_REQUEST_BODY_READ_TIMEOUT_MS,
        ),
        Some(Duration::from_millis(MIN_REQUEST_BODY_READ_TIMEOUT_MS))
    );
    assert_eq!(
        parse_optional_duration_ms(
            Some("120000"),
            MIN_REQUEST_BODY_READ_TIMEOUT_MS,
            MAX_REQUEST_BODY_READ_TIMEOUT_MS,
        ),
        Some(Duration::from_millis(120_000))
    );
    assert_eq!(
        parse_optional_duration_ms(
            Some("900000"),
            MIN_REQUEST_BODY_READ_TIMEOUT_MS,
            MAX_REQUEST_BODY_READ_TIMEOUT_MS,
        ),
        Some(Duration::from_millis(MAX_REQUEST_BODY_READ_TIMEOUT_MS))
    );
}

#[test]
fn gate_limit_parser_defaults_to_auto() {
    assert_eq!(
        parse_gate_limit_value(None, TEST_PROFILE, TEST_CAPACITY),
        Some(12_288)
    );
    assert_eq!(
        parse_gate_limit_value(Some("auto"), TEST_PROFILE, TEST_CAPACITY),
        Some(12_288)
    );
    assert_eq!(
        parse_gate_limit_value(Some("  AUTO  "), TEST_PROFILE, TEST_CAPACITY),
        Some(12_288)
    );
}

#[test]
fn auth_snapshot_load_gate_auto_limit_uses_smaller_frontdoor_profile() {
    assert_eq!(
        parse_gate_limit_value(
            Some("auto"),
            AUTH_SNAPSHOT_LOAD_GATE_AUTO_PROFILE,
            TEST_CAPACITY
        ),
        Some(192)
    );
}

#[test]
fn gate_limit_parser_accepts_fixed_numbers() {
    assert_eq!(
        parse_gate_limit_value(Some("4096"), TEST_PROFILE, TEST_CAPACITY),
        Some(4096)
    );
    assert_eq!(
        parse_gate_limit_value(
            Some("20000"),
            UPSTREAM_TARGET_GATE_AUTO_PROFILE,
            TEST_CAPACITY
        ),
        Some(20_000)
    );
    assert_eq!(
        parse_gate_limit_value(
            Some("20000"),
            UPSTREAM_EXECUTION_GATE_AUTO_PROFILE,
            TEST_CAPACITY
        ),
        Some(20_000)
    );
}

#[test]
fn gate_limit_parser_accepts_off_and_legacy_zero() {
    for value in ["off", "none", "disabled", "disable", "0"] {
        assert_eq!(
            parse_gate_limit_value(Some(value), TEST_PROFILE, TEST_CAPACITY),
            None
        );
    }
}

#[test]
fn auto_gate_limit_respects_fd_budget_when_fd_limit_is_low() {
    assert_eq!(
        parse_gate_limit_value(
            Some("auto"),
            TEST_PROFILE,
            GateAutoCapacity {
                cpu_parallelism: 32,
                fd_soft_limit: 1024,
            },
        ),
        Some(448)
    );
}
