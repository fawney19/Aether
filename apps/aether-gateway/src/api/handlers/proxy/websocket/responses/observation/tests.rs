use serde_json::json;

use super::ResponsesStructuredTerminalObserver;

fn report_context() -> serde_json::Value {
    json!({
        "provider_api_format": "openai:responses",
        "client_api_format": "openai:responses",
    })
}

#[test]
fn structured_events_reach_the_terminal_summary_without_sse_text() {
    let context = report_context();
    let created =
        json!({"type": "response.created", "response": {"id": "resp_ws", "model": "gpt-5-codex"}});
    let completed = json!({
        "type": "response.completed",
        "response": {
            "id": "resp_ws",
            "model": "gpt-5-codex",
            "status": "completed",
            "usage": {"input_tokens": 9, "output_tokens": 4, "total_tokens": 13},
        },
    });

    let mut observer = ResponsesStructuredTerminalObserver::default();
    observer.observe_events(&context, &[&created, &completed]);
    let summary = observer.finish(&context);

    assert!(summary.observed_finish);
    assert_eq!(summary.response_id.as_deref(), Some("resp_ws"));
    let usage = summary
        .standardized_usage
        .as_ref()
        .expect("a completed response carries usage");
    assert_eq!(usage.input_tokens, 9);
    assert_eq!(usage.output_tokens, 4);
    assert!(summary.parser_error.is_none());
}

/// 批量帧里的多个事件按顺序喂入，usage 不能因为批量而丢失。
#[test]
fn a_batched_frame_keeps_the_usage_of_its_last_event() {
    let context = report_context();
    let events = [
        json!({"type": "response.created", "response": {"id": "resp_ws", "model": "m"}}),
        json!({
            "type": "response.output_text.delta",
            "item_id": "msg",
            "output_index": 0,
            "content_index": 0,
            "delta": "hi",
        }),
        json!({
            "type": "response.completed",
            "response": {
                "id": "resp_ws",
                "model": "m",
                "status": "completed",
                "usage": {"input_tokens": 3, "output_tokens": 1, "total_tokens": 4},
            },
        }),
    ];
    let borrowed: Vec<&serde_json::Value> = events.iter().collect();

    let mut observer = ResponsesStructuredTerminalObserver::default();
    observer.observe_events(&context, &borrowed);
    let summary = observer.finish(&context);

    let usage = summary
        .standardized_usage
        .as_ref()
        .expect("usage survives batching");
    assert_eq!(usage.input_tokens, 3);
    assert_eq!(usage.output_tokens, 1);
    assert_eq!(usage.dimensions.get("total_tokens"), Some(&json!(4)));
}

#[test]
fn future_and_provider_private_events_are_ignored_only_by_the_side_observer() {
    let context = report_context();
    let private = json!({
        "type": "codex.response.metadata",
        "private_future_field": {"shape": "unknown"},
    });
    let future = json!({
        "type": "response.future_capability.delta",
        "future_capability": {"nested": [1, 2, 3]},
    });
    let completed = json!({
        "type": "response.completed",
        "response": {
            "id": "resp_future",
            "model": "future-model",
            "status": "completed",
            "future_response_field": {"also": "unknown"},
            "usage": {"input_tokens": 5, "output_tokens": 2, "total_tokens": 7},
        },
    });

    let mut observer = ResponsesStructuredTerminalObserver::default();
    observer.observe_events(&context, &[&private, &future, &completed]);
    let summary = observer.finish(&context);

    assert!(summary.observed_finish);
    assert_eq!(summary.response_id.as_deref(), Some("resp_future"));
    assert_eq!(summary.unknown_event_count, 0);
    assert_eq!(
        summary
            .standardized_usage
            .as_ref()
            .map(|usage| (usage.input_tokens, usage.output_tokens)),
        Some((5, 2))
    );
    assert!(summary.parser_error.is_none());
}

#[test]
fn a_disabled_observer_reports_the_parser_error() {
    let context = report_context();
    let mut observer = ResponsesStructuredTerminalObserver::default();
    observer.disable_with_error("upstream event was not valid JSON");
    let summary = observer.finish(&context);
    assert_eq!(
        summary.parser_error.as_deref(),
        Some("upstream event was not valid JSON")
    );
}
