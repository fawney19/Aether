use std::collections::BTreeMap;

use base64::Engine as _;

use super::{
    enforce_provider_api_operation_invariants, original_request_body_base64, AdaptationMode,
    AiRequestGzipPolicy, OriginalRequestPayload,
};
use crate::execution::serving::ApiOperation;

fn request_parts_with_original_payload(
    body_json: serde_json::Value,
    body_bytes: &[u8],
) -> http::request::Parts {
    let (mut parts, ()) = http::Request::new(()).into_parts();
    parts
        .extensions
        .insert(OriginalRequestPayload::from_parsed_json(
            body_json, body_bytes,
        ));
    parts
}

#[test]
fn count_tokens_invariants_win_after_provider_routing_mutations() {
    let mut body = serde_json::json!({
        "model": "claude-sonnet-4",
        "messages": [],
        "stream": true
    });
    let mut headers = BTreeMap::from([
        ("Accept".to_string(), "text/event-stream".to_string()),
        ("Content-Type".to_string(), "text/plain".to_string()),
        ("x-provider-route".to_string(), "kept".to_string()),
    ]);

    enforce_provider_api_operation_invariants(
        Some(ApiOperation::ClaudeCountTokens),
        Some(&mut body),
        &mut headers,
    );

    assert!(body.get("stream").is_none());
    assert_eq!(
        headers.get("accept").map(String::as_str),
        Some("application/json")
    );
    assert_eq!(
        headers.get("content-type").map(String::as_str),
        Some("application/json")
    );
    assert_eq!(
        headers.get("x-provider-route").map(String::as_str),
        Some("kept")
    );
    assert_eq!(
        headers
            .keys()
            .filter(|name| name.eq_ignore_ascii_case("accept"))
            .count(),
        1
    );
    assert_eq!(
        headers
            .keys()
            .filter(|name| name.eq_ignore_ascii_case("content-type"))
            .count(),
        1
    );
}

#[test]
fn unchanged_same_format_body_preserves_original_json_bytes() {
    let raw = br#"{ "unknown": {"enabled":true}, "messages": [], "model": "claude-sonnet-4" }"#;
    let body_json: serde_json::Value = serde_json::from_slice(raw).expect("body should parse");
    let parts = request_parts_with_original_payload(body_json.clone(), raw);

    let encoded = original_request_body_base64(
        &parts,
        Some(&body_json),
        AdaptationMode::NativeTransparent,
        false,
        true,
        None,
        None,
    )
    .expect("unchanged request should retain exact bytes");

    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .expect("body should decode"),
        raw
    );
}

#[test]
fn request_edits_or_encoding_disable_original_json_bytes() {
    let raw = br#"{"model":"claude-sonnet-4","messages":[]}"#;
    let body_json: serde_json::Value = serde_json::from_slice(raw).expect("body should parse");
    let parts = request_parts_with_original_payload(body_json.clone(), raw);
    let changed_body = serde_json::json!({
        "model": "claude-sonnet-4-5",
        "messages": []
    });

    assert!(original_request_body_base64(
        &parts,
        Some(&changed_body),
        AdaptationMode::NativeTransparent,
        false,
        true,
        None,
        None,
    )
    .is_none());
    assert!(original_request_body_base64(
        &parts,
        Some(&body_json),
        AdaptationMode::NativeTransparent,
        true,
        true,
        None,
        None,
    )
    .is_none());
    assert!(original_request_body_base64(
        &parts,
        Some(&body_json),
        AdaptationMode::NativeTransparent,
        false,
        false,
        None,
        None,
    )
    .is_none());
    assert!(original_request_body_base64(
        &parts,
        Some(&body_json),
        AdaptationMode::SameFormatCompat,
        false,
        true,
        None,
        None,
    )
    .is_none());
    assert!(original_request_body_base64(
        &parts,
        Some(&body_json),
        AdaptationMode::NativeTransparent,
        false,
        true,
        Some("gzip"),
        None,
    )
    .is_none());
    assert!(original_request_body_base64(
        &parts,
        Some(&body_json),
        AdaptationMode::NativeTransparent,
        false,
        true,
        None,
        Some(&AiRequestGzipPolicy {
            enabled: Some(true),
            min_bytes: Some(1),
        }),
    )
    .is_none());
}
