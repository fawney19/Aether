use super::*;

fn identity<'a>(endpoint_id: &'a str, candidate_id: &'a str) -> TargetSelectCandidateIdentity<'a> {
    TargetSelectCandidateIdentity {
        provider_id: "provider",
        endpoint_id,
        key_id: "key",
        candidate_id,
    }
}

#[test]
fn target_select_score_prefers_lower_in_flight() {
    let busy = identity("endpoint-a", "candidate-a");
    let idle = identity("endpoint-b", "candidate-b");

    assert!(
        target_select_score(7, "http://127.0.0.1:18182|proxy=-", &idle, 1, 0, 10)
            < target_select_score(7, "http://127.0.0.1:18181|proxy=-", &busy, 0, 5, 0)
    );
}

#[test]
fn target_select_tie_break_distinguishes_equivalent_targets() {
    let left = identity("endpoint-a", "candidate-a");
    let right = identity("endpoint-b", "candidate-b");

    assert_ne!(
        target_select_tie_break(11, "http://127.0.0.1:18181|proxy=-", &left, 0),
        target_select_tie_break(11, "http://127.0.0.1:18182|proxy=-", &right, 1)
    );
}

#[test]
fn select_target_index_prefers_lower_in_flight_target() {
    let choices = [
        TargetSelectChoice {
            target_key: "http://127.0.0.1:18181|proxy=-",
            identity: identity("endpoint-a", "candidate-a"),
            in_flight: 8,
            selection_pressure_total: 0,
        },
        TargetSelectChoice {
            target_key: "http://127.0.0.1:18182|proxy=-",
            identity: identity("endpoint-b", "candidate-b"),
            in_flight: 1,
            selection_pressure_total: 100,
        },
    ];

    assert_eq!(select_target_index(17, &choices), 1);
}

#[test]
fn select_target_index_uses_selection_pressure_before_tie_break() {
    let choices = [
        TargetSelectChoice {
            target_key: "http://127.0.0.1:18181|proxy=-",
            identity: identity("endpoint-a", "candidate-a"),
            in_flight: 0,
            selection_pressure_total: 20,
        },
        TargetSelectChoice {
            target_key: "http://127.0.0.1:18182|proxy=-",
            identity: identity("endpoint-b", "candidate-b"),
            in_flight: 0,
            selection_pressure_total: 1,
        },
    ];

    assert_eq!(select_target_index(19, &choices), 1);
}

#[test]
fn fixed_order_disables_stream_target_selection() {
    assert_eq!(
        openai_chat_stream_target_select_window_for_mode(Some(RoutingSchedulingMode::FixedOrder,)),
        1
    );
}
