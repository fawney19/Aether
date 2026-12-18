use serde_json::json;

use super::{
    connection_local_terminal_response_id, evicted_default_lane_continuation_response_id,
    persistable_terminal_response_id, LogicalTurn, ParsedResponsesWebSocketFrame,
};

#[test]
fn cross_connection_registration_requires_explicit_store_true_and_a_success_terminal() {
    let completed = ParsedResponsesWebSocketFrame::parse(
        r#"{"type":"response.completed","response":{"id":"resp_persisted"}}"#,
    )
    .expect("valid completed event");
    let failed = ParsedResponsesWebSocketFrame::parse(
        r#"{"type":"response.failed","response":{"id":"resp_failed"}}"#,
    )
    .expect("valid failed event");

    let omitted_or_false = LogicalTurn::new(
        json!({"type": "response.create", "store": false}),
        1,
        "logical-local".to_string(),
    );
    assert_eq!(
        persistable_terminal_response_id(Some(&omitted_or_false), &completed),
        None,
        "store=false or an omitted provider-side store must remain connection-local"
    );
    assert_eq!(persistable_terminal_response_id(None, &completed), None);
    assert_eq!(
        connection_local_terminal_response_id(Some(&omitted_or_false), &completed),
        Some("resp_persisted"),
        "store=false continuations remain valid on the same physical socket"
    );
    assert_eq!(
        connection_local_terminal_response_id(None, &completed),
        None
    );

    let persisted = LogicalTurn::new(
        json!({"type": "response.create", "store": true}),
        1,
        "logical-persisted".to_string(),
    )
    .with_provider_store(true);
    assert_eq!(
        persistable_terminal_response_id(Some(&persisted), &completed),
        Some("resp_persisted")
    );
    assert_eq!(
        persistable_terminal_response_id(Some(&persisted), &failed),
        None,
        "a failed terminal must never establish cross-connection ownership"
    );

    let continuation = LogicalTurn::new(
        json!({
            "type": "response.create",
            "previous_response_id": "resp_parent"
        }),
        2,
        "logical-continuation".to_string(),
    );
    assert_eq!(
        evicted_default_lane_continuation_response_id(Some(&continuation), &failed),
        Some("resp_parent")
    );
    assert_eq!(
        evicted_default_lane_continuation_response_id(Some(&continuation), &completed),
        None
    );
}
