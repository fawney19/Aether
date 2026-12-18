use serde_json::json;

use super::{LogicalTurn, ResponsesTurnState};

/// attempt 的测试替身：只需要能被 move，不需要 AppState 或真实 socket。
#[derive(Debug, PartialEq, Eq)]
struct FakeAttempt(u32);

fn logical() -> LogicalTurn {
    LogicalTurn::new(
        json!({"type": "response.create", "model": "gpt-5.6-sol"}),
        7,
        "logical-turn".to_string(),
    )
}

#[test]
fn concurrency_activity_survives_retry_and_ends_with_the_logical_turn() {
    let activity =
        std::sync::Arc::new(crate::observability::request_activity::RequestActivity::default());
    let first = logical().with_turn_control(super::ResponsesWebSocketTurnControl {
        decision: crate::api::control::GatewayControlDecision::synthetic(
            "/v1/responses",
            Some("ai_public".into()),
            None,
            None,
            None,
        ),
        auth_snapshot: None,
        rpm_bypassed: false,
        activity: std::sync::Arc::new(activity.begin()),
    });
    let mut state = ResponsesTurnState::Idle;
    state.begin(first, FakeAttempt(1));
    assert_eq!(activity.active(), 1);
    assert_eq!(state.detach_attempt(), Some(FakeAttempt(1)));
    assert_eq!(
        activity.active(),
        1,
        "transparent retry retains one logical request"
    );
    state.resume(FakeAttempt(2)).unwrap();
    assert_eq!(activity.active(), 1);
    assert_eq!(state.end(), Some(FakeAttempt(2)));
    assert_eq!(activity.active(), 0);

    let logical = logical().with_turn_control(super::ResponsesWebSocketTurnControl {
        decision: crate::api::control::GatewayControlDecision::synthetic(
            "/v1/responses",
            Some("ai_public".into()),
            None,
            None,
            None,
        ),
        auth_snapshot: None,
        rpm_bypassed: false,
        activity: std::sync::Arc::new(activity.begin()),
    });
    state.begin(logical, FakeAttempt(3));
    drop(state);
    assert_eq!(activity.active(), 0, "disconnect drops the logical request");
}

/// 透明重试失败之后：旧 attempt 已经被 detach 并结算过，logical turn 仍停在
/// `Replanning`。此时 `end()` 不能再交出 attempt，否则同一个 attempt 会被
/// 结算两次（两条 usage terminal、两次 pool lease 释放）。
#[test]
fn ending_a_replanning_turn_does_not_hand_out_a_second_attempt() {
    let mut state = ResponsesTurnState::Idle;
    state.begin(logical(), FakeAttempt(1));

    let detached = state.detach_attempt();
    assert_eq!(
        detached,
        Some(FakeAttempt(1)),
        "the attempt is settled once"
    );
    assert!(matches!(state, ResponsesTurnState::Replanning { .. }));

    // 结算已经发生，没有第二个 attempt 可交。
    assert!(
        state.end().is_none(),
        "a replanning turn must not yield a second attempt to settle"
    );
    assert!(state.accepts_new_response_create());
}

#[test]
fn idle_has_no_turn_and_accepts_a_new_response_create() {
    let state = ResponsesTurnState::<FakeAttempt>::Idle;

    assert!(!state.response_in_flight());
    assert!(state.accepts_new_response_create());
    assert!(state.logical().is_none());
    assert!(state.attempt().is_none());
}

#[test]
fn beginning_a_turn_makes_the_response_in_flight_and_blocks_a_second_one() {
    let mut state = ResponsesTurnState::Idle;
    state.begin(logical(), FakeAttempt(1));

    assert!(state.response_in_flight());
    assert!(!state.accepts_new_response_create());
    assert_eq!(state.logical().map(|logical| logical.turn_index), Some(7));
    assert_eq!(state.attempt(), Some(&FakeAttempt(1)));
}

#[test]
fn detaching_an_attempt_keeps_the_logical_turn_but_ends_the_in_flight_response() {
    let mut state = ResponsesTurnState::Idle;
    state.begin(logical(), FakeAttempt(1));

    assert_eq!(state.detach_attempt(), Some(FakeAttempt(1)));
    assert!(!state.response_in_flight());
    assert!(!state.accepts_new_response_create());
    assert!(state.attempt().is_none());
    assert_eq!(
        state
            .logical()
            .map(|logical| logical.logical_turn_id.clone()),
        Some("logical-turn".to_string())
    );
    // 幂等：已经没有 attempt 了，再取一次不会伪造一个出来。
    assert_eq!(state.detach_attempt(), None);
}

#[test]
fn resuming_replaces_the_attempt_of_the_same_logical_turn() {
    let mut state = ResponsesTurnState::Idle;
    state.begin(logical(), FakeAttempt(1));
    state
        .logical_mut()
        .expect("a responding turn always has its logical turn")
        .turn_attempt = 2;
    let _ = state.detach_attempt();

    assert_eq!(state.resume(FakeAttempt(2)), Ok(()));
    assert!(state.response_in_flight());
    assert_eq!(state.attempt(), Some(&FakeAttempt(2)));
    assert_eq!(state.logical().map(|logical| logical.turn_attempt), Some(2));
}

#[test]
fn resuming_without_a_logical_turn_hands_the_attempt_back() {
    let mut state = ResponsesTurnState::Idle;

    assert_eq!(state.resume(FakeAttempt(9)), Err(FakeAttempt(9)));
    assert!(state.accepts_new_response_create());

    state.begin(logical(), FakeAttempt(1));
    assert_eq!(state.resume(FakeAttempt(9)), Err(FakeAttempt(9)));
    assert_eq!(state.attempt(), Some(&FakeAttempt(1)));
}

#[test]
fn ending_a_turn_clears_both_the_logical_turn_and_the_attempt() {
    let mut state = ResponsesTurnState::Idle;
    state.begin(logical(), FakeAttempt(1));

    assert_eq!(state.end(), Some(FakeAttempt(1)));
    assert!(state.accepts_new_response_create());
    assert!(state.logical().is_none());

    // 从 Replanning 结束时没有 attempt 要交出，但 logical turn 同样必须清掉。
    state.begin(logical(), FakeAttempt(2));
    let _ = state.detach_attempt();
    assert_eq!(state.end(), None);
    assert!(state.accepts_new_response_create());
    assert!(state.logical().is_none());
}

#[test]
fn quota_retry_safety_lives_on_the_logical_turn() {
    let mut state = ResponsesTurnState::Idle;
    state.begin(logical(), FakeAttempt(1));

    assert_eq!(
        state
            .logical()
            .and_then(LogicalTurn::quota_retry_block_reason),
        None
    );
    state
        .logical_mut()
        .expect("logical turn")
        .mark_retry_unsafe("standard_response_event");
    assert_eq!(
        state
            .logical()
            .and_then(LogicalTurn::quota_retry_block_reason),
        Some("standard_response_event")
    );
    // 重绑后仍是同一个 logical turn，重放安全结论不能被 attempt 轮换洗掉。
    let _ = state.detach_attempt();
    assert_eq!(state.resume(FakeAttempt(2)), Ok(()));
    assert_eq!(
        state
            .logical()
            .and_then(LogicalTurn::quota_retry_block_reason),
        Some("standard_response_event")
    );
}
