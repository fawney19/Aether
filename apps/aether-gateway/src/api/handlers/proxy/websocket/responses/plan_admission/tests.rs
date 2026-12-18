use super::{
    map_plan_admission_error, plan_permit_loss_error, responses_websocket_plan_admission_close,
};
use crate::admission::plan::{PlanUsageAdmissionError, PlanUsagePolicyRejection};

#[test]
fn plan_limit_rejection_is_a_machine_readable_429() {
    let error = PlanUsageAdmissionError::Rejected(PlanUsagePolicyRejection {
        metric: "request_count",
        limit: 10.0,
        retry_after: 60,
        window: "rolling",
    });

    let mapped = map_plan_admission_error(&error);
    assert_eq!(mapped.status, 429);
    assert_eq!(mapped.error_type, "rate_limit_error");
    assert_eq!(mapped.code, "plan_usage_limit_exceeded");
    assert_eq!(
        responses_websocket_plan_admission_close(&error),
        (1013, "plan_usage_limit_exceeded")
    );
}

#[test]
fn saturated_plan_concurrency_uses_the_same_limit_error() {
    let error =
        PlanUsageAdmissionError::Runtime(aether_runtime_state::RuntimeSemaphoreError::Saturated {
            gate: "plan_usage_concurrency",
            limit: 2,
        });

    let mapped = map_plan_admission_error(&error);
    assert_eq!(mapped.status, 429);
    assert_eq!(mapped.code, "plan_usage_limit_exceeded");
}

#[test]
fn lost_plan_permit_is_a_retryable_client_visible_503() {
    let mapped = plan_permit_loss_error();

    assert_eq!(mapped.status, 503);
    assert_eq!(mapped.error_type, "server_error");
    assert_eq!(mapped.code, "plan_usage_concurrency_unavailable");
    assert_eq!(mapped.close_code, 1013);
    assert_eq!(mapped.close_reason, "plan_usage_concurrency_unavailable");
}
