use serde_json::json;

use super::{
    continuation_constraint, parse_response_create_event, pinned_continuation_planning_event,
    ContinuationConstraint,
};

#[test]
fn invalid_client_text_does_not_poison_the_next_response_create() {
    assert_eq!(
        parse_response_create_event("not-json")
            .expect_err("invalid JSON")
            .code,
        "invalid_response_create"
    );
    assert_eq!(
        parse_response_create_event("[]")
            .expect_err("non-object JSON")
            .code,
        "invalid_response_create"
    );
    assert_eq!(
        parse_response_create_event(r#"{"type":"response.cancel"}"#)
            .expect_err("wrong event type")
            .code,
        "expected_response_create"
    );
    for invalid_previous_response_id in [
        r#"{"type":"response.create","previous_response_id":""}"#,
        r#"{"type":"response.create","previous_response_id":42}"#,
        r#"{"type":"response.create","previous_response_id":{"id":"resp_1"}}"#,
    ] {
        assert_eq!(
            parse_response_create_event(invalid_previous_response_id)
                .expect_err("invalid previous_response_id")
                .code,
            "invalid_response_create_previous_response_id"
        );
    }
    let invalid_previous_on_named_lane = parse_response_create_event(
        r#"{"type":"response.create","stream_id":"main","previous_response_id":""}"#,
    )
    .expect_err("invalid previous_response_id must retain a valid lane identity");
    assert_eq!(
        invalid_previous_on_named_lane.code,
        "invalid_response_create_previous_response_id"
    );
    assert_eq!(
        invalid_previous_on_named_lane.stream_id.as_deref(),
        Some("main")
    );
    let named_stream =
        parse_response_create_event(r#"{"type":"response.create","stream_id":"main-lane_1.test"}"#)
            .expect_err("named streams are not implemented");
    assert_eq!(
        named_stream.code,
        "responses_websocket_named_stream_unsupported"
    );
    assert_eq!(named_stream.stream_id.as_deref(), Some("main-lane_1.test"));
    for invalid_stream_id in [
        r#"{"type":"response.create","stream_id":null}"#,
        r#"{"type":"response.create","stream_id":""}"#,
        r#"{"type":"response.create","stream_id":"not/a/lane"}"#,
    ] {
        let error = parse_response_create_event(invalid_stream_id)
            .expect_err("invalid stream_id must be rejected");
        assert_eq!(error.code, "invalid_response_create_stream_id");
        assert_eq!(error.stream_id, None);
    }

    let valid = parse_response_create_event(
        r#"{"type":"response.create","model":"gpt-test","store":true}"#,
    )
    .expect("a valid event after rejected text should still parse");
    assert_eq!(valid["type"], "response.create");
    assert_eq!(valid["store"], true);
}

#[test]
fn continuation_without_an_upstream_never_falls_through_to_replanning() {
    let continuation = json!({
        "type": "response.create",
        "previous_response_id": "resp-previous",
    });

    assert_eq!(
        continuation_constraint(&continuation, "gpt-current", false, true),
        Ok(Some(ContinuationConstraint::UpstreamUnavailable))
    );
    assert_eq!(
        continuation_constraint(&continuation, "gpt-current", true, true),
        Ok(Some(ContinuationConstraint::Pinned))
    );
    assert_eq!(
        continuation_constraint(
            &json!({"type": "response.create", "model": "gpt-current"}),
            "gpt-current",
            false,
            false,
        ),
        Ok(None)
    );
}

#[test]
fn model_changing_continuation_never_falls_through_to_replanning() {
    let continuation = json!({
        "type": "response.create",
        "model": "gpt-other",
        "previous_response_id": "resp-previous",
    });

    assert_eq!(
        continuation_constraint(&continuation, "gpt-current", true, true),
        Ok(Some(ContinuationConstraint::ModelChangeUnsupported))
    );
}

#[test]
fn unknown_same_socket_response_id_never_reaches_the_pinned_provider() {
    let continuation = json!({
        "type": "response.create",
        "model": "gpt-current",
        "previous_response_id": "resp_from_another_principal",
    });

    assert_eq!(
        continuation_constraint(&continuation, "gpt-current", true, false),
        Ok(Some(ContinuationConstraint::UnknownResponseId))
    );
}

#[test]
fn pinned_planning_uses_the_canonical_bound_model() {
    let client_event = json!({
        "type": "response.create",
        "model": "  GPT-CURRENT  ",
        "previous_response_id": "resp-previous",
    });

    let planning = pinned_continuation_planning_event(&client_event, "gpt-current")
        .expect("a same-model continuation should normalize");
    assert_eq!(planning["model"], "gpt-current");
    assert_eq!(client_event["model"], "  GPT-CURRENT  ");
    assert_eq!(planning["previous_response_id"], "resp-previous");
}
