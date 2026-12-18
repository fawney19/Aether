use super::{
    frontdoor_self_loop_public_ai_path, gateway_frontdoor_self_loop_guard_matches_with_port,
};

#[test]
fn realtime_is_protected_from_frontdoor_self_loops() {
    assert!(frontdoor_self_loop_public_ai_path("/v1/realtime"));
    assert!(frontdoor_self_loop_public_ai_path("/v1/realtime/calls"));
    assert!(gateway_frontdoor_self_loop_guard_matches_with_port(
        8084,
        "ws://127.0.0.1:8084/v1/realtime?model=gpt-realtime"
    ));
    assert!(gateway_frontdoor_self_loop_guard_matches_with_port(
        8084,
        "wss://localhost:8084/v1/realtime?model=gpt-realtime"
    ));
}
