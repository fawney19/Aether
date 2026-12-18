use super::{model_from_query, RealtimeUsageObserver};

#[test]
fn model_query_requires_one_bounded_model_and_ignores_safe_hints() {
    assert_eq!(
        model_from_query(Some("trace=1&model=gpt-realtime-client")),
        Ok("gpt-realtime-client".to_string())
    );
    assert!(model_from_query(None).is_err());
    assert!(model_from_query(Some("model=a&MODEL=b")).is_err());
    assert!(model_from_query(Some("model=a&key=secret")).is_err());
    assert!(model_from_query(Some(format!("model={}", "x".repeat(257)).as_str())).is_err());
}

#[test]
fn response_done_usage_is_observed_once_without_reconstructing_events() {
    let event = serde_json::json!({
        "type": "response.done",
        "future_server_field": {"opaque": true},
        "response": {
            "id": "resp_1",
            "usage": {
                "input_tokens": 12,
                "output_tokens": 7,
                "total_tokens": 19,
                "input_token_details": {"cached_tokens": 4, "audio_tokens": 3},
                "output_token_details": {"audio_tokens": 2}
            }
        }
    })
    .to_string();
    let mut observer = RealtimeUsageObserver::default();
    observer.observe(event.as_str());
    observer.observe(event.as_str());

    let totals = observer.totals();
    assert_eq!(totals.responses, 1);
    assert_eq!(totals.input_tokens, 12);
    assert_eq!(totals.output_tokens, 7);
    assert_eq!(totals.total_tokens, 19);
    assert_eq!(totals.cached_input_tokens, 4);
    assert_eq!(totals.input_audio_tokens, 3);
    assert_eq!(totals.output_audio_tokens, 2);
}

#[test]
fn missing_total_tokens_uses_authoritative_component_sum() {
    let mut observer = RealtimeUsageObserver::default();
    observer.observe(
        serde_json::json!({
            "type": "response.done",
            "response": {
                "id": "resp_without_total",
                "usage": {"input_tokens": 9, "output_tokens": 4}
            }
        })
        .to_string()
        .as_str(),
    );

    assert_eq!(observer.totals().total_tokens, 13);
}
