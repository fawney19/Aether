use serde_json::json;

use super::responses_lite_static_config_after_rebind;
use crate::api::handlers::proxy::websocket::responses::request::{
    prepare_responses_lite_continuation, ResponsesLiteStaticConfig,
};

#[test]
fn quota_rebind_preserves_the_raw_responses_lite_static_hash() {
    let raw = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "instructions": "Contact alice@example.com before using the tool",
        "tools": [{
            "type": "function",
            "name": "lookup",
            "description": "Look up alice@example.com",
            "parameters": {"type": "object", "properties": {}}
        }],
        "input": [{"role": "user", "content": "hello"}]
    });
    let redacted_replay = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "instructions": "Contact <EMAIL_2> before using the tool",
        "tools": [{
            "type": "function",
            "name": "lookup",
            "description": "Look up <EMAIL_1>",
            "parameters": {"type": "object", "properties": {}}
        }],
        "input": [{"role": "user", "content": "hello"}]
    });
    let raw_static_config = ResponsesLiteStaticConfig::from_response_create(&raw);
    let redacted_static_config = ResponsesLiteStaticConfig::from_response_create(&redacted_replay);
    assert_ne!(raw_static_config, redacted_static_config);

    let rebound_static_config = responses_lite_static_config_after_rebind(
        Some(raw_static_config.clone()),
        Some(redacted_static_config),
    )
    .expect("the replacement still uses Responses Lite");
    assert_eq!(rebound_static_config, raw_static_config);

    let continuation = json!({
        "type": "response.create",
        "model": "gpt-5.6-sol",
        "previous_response_id": "resp_after_quota_retry",
        "instructions": "Contact alice@example.com before using the tool",
        "tools": [{
            "type": "function",
            "name": "lookup",
            "description": "Look up alice@example.com",
            "parameters": {"type": "object", "properties": {}}
        }],
        "input": [{
            "type": "function_call_output",
            "call_id": "call_1",
            "output": "ok"
        }]
    });
    let prepared = prepare_responses_lite_continuation(&continuation, &rebound_static_config)
        .expect("an unchanged plaintext continuation must survive a quota retry");
    assert!(prepared.get("tools").is_none());
    assert!(prepared.get("instructions").is_none());
}

#[test]
fn quota_rebind_still_tracks_the_replacement_contract() {
    let raw = ResponsesLiteStaticConfig::from_response_create(&json!({
        "type": "response.create",
        "tools": [{"type": "function", "name": "lookup", "parameters": {}}]
    }));
    let replacement = ResponsesLiteStaticConfig::from_response_create(&json!({
        "type": "response.create",
        "instructions": "replacement"
    }));

    assert_eq!(
        responses_lite_static_config_after_rebind(Some(raw), None),
        None,
        "a non-Lite replacement must clear the Lite chain marker"
    );
    assert_eq!(
        responses_lite_static_config_after_rebind(None, Some(replacement.clone())),
        Some(replacement),
        "a newly selected Lite contract has no earlier raw hash to preserve"
    );
}
