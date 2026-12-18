use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;

use super::{
    attach_request_diagnostics_and_candidate_start_timing_to_report_context,
    calibrate_candidate_first_byte_elapsed_ms, end_to_end_first_byte_time_ms_from_candidate_start,
    RequestDiagnostics,
};

#[test]
fn candidate_first_byte_calibration_includes_pre_transport_wait() {
    assert_eq!(
        calibrate_candidate_first_byte_elapsed_ms(826, Some(626), Some(120)),
        Some(320)
    );
}

#[test]
fn end_to_end_first_byte_matches_candidate_ttfb_without_prior_retry() {
    assert_eq!(
        end_to_end_first_byte_time_ms_from_candidate_start(Some(626), Some(0), Some(120)),
        Some(120)
    );
}

#[test]
fn end_to_end_first_byte_includes_time_spent_before_successful_retry() {
    assert_eq!(
        end_to_end_first_byte_time_ms_from_candidate_start(Some(10_626), Some(10_000), Some(120),),
        Some(10_120)
    );
}

#[test]
fn explicit_diagnostics_add_end_to_end_and_first_byte_timing() {
    let diagnostics = Arc::new(RequestDiagnostics::default());
    let accepted_at = Instant::now() - Duration::from_millis(1_000);
    let candidate_started_at = accepted_at + Duration::from_millis(800);
    diagnostics.record_request_accepted_at(accepted_at);

    let context = attach_request_diagnostics_and_candidate_start_timing_to_report_context(
        Some(json!({"candidate_index": 1})),
        Some(&diagnostics),
        Some(candidate_started_at),
        Some(50),
    )
    .expect("diagnostics context should build");

    let end_to_end = context["end_to_end_time_ms"]
        .as_u64()
        .expect("end-to-end timing should exist");
    let first_byte = context["end_to_end_first_byte_time_ms"]
        .as_u64()
        .expect("first-byte timing should exist");
    assert!(end_to_end >= 1_000);
    assert_eq!(first_byte, 850);
}
