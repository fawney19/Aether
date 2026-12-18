use super::*;
use base64::Engine as _;

#[test]
fn headers_to_json_preserves_original_headers_at_source() {
    let mut headers = BTreeMap::new();
    headers.insert(
        "authorization".to_string(),
        "Bearer eyJhbGciOiJSUzI1NiJ9.body.signature".to_string(),
    );
    headers.insert("user-agent".to_string(), "codex-tui/0.1".to_string());
    headers.insert(
        "x-api-key".to_string(),
        "sk-proj-1234567890abcdef".to_string(),
    );

    let value = headers_to_json(&headers).expect("expected object");
    let object = value.as_object().expect("expected object");

    let auth = object
        .get("authorization")
        .and_then(|v| v.as_str())
        .expect("authorization should be string");
    assert_eq!(auth, "Bearer eyJhbGciOiJSUzI1NiJ9.body.signature");

    let api_key = object
        .get("x-api-key")
        .and_then(|v| v.as_str())
        .expect("x-api-key should be string");
    assert_eq!(api_key, "sk-proj-1234567890abcdef");

    assert_eq!(
        object.get("user-agent").and_then(|v| v.as_str()),
        Some("codex-tui/0.1"),
    );
}

#[test]
fn headers_to_json_returns_none_for_empty_headers() {
    assert!(headers_to_json(&BTreeMap::new()).is_none());
}

#[test]
fn validate_usage_headers_in_json_value_handles_object_form() {
    let value = json!({
        "Authorization": "Bearer eyJhbGciOiJSUzI1NiJ9.body.signature",
        "Cookie": "session=verylongcookievalue1234",
        "Accept": "application/json",
    });
    let captured =
        validate_usage_headers_in_json_value(Some(value)).expect("captured value should exist");
    let object = captured.as_object().expect("expected object");

    let auth = object
        .get("Authorization")
        .and_then(|v| v.as_str())
        .expect("Authorization should be string");
    assert_eq!(auth, "Bearer eyJhbGciOiJSUzI1NiJ9.body.signature");

    let cookie = object
        .get("Cookie")
        .and_then(|v| v.as_str())
        .expect("Cookie should be string");
    assert_eq!(cookie, "session=verylongcookievalue1234");

    assert_eq!(
        object.get("Accept").and_then(|v| v.as_str()),
        Some("application/json"),
    );
}

#[test]
fn validate_usage_headers_discards_non_object() {
    // None 输入返回 None
    assert!(validate_usage_headers_in_json_value(None).is_none());
    // 非 object 不是可验证的 header map，直接丢弃。
    let masked = validate_usage_headers_in_json_value(Some(json!("not an object")));
    assert_eq!(masked, None);
}

#[test]
fn resolve_error_message_extracts_generic_message_from_base64_body() {
    let body_base64 = base64::engine::general_purpose::STANDARD.encode(
        serde_json::to_vec(&json!({
            "message": "upstream exploded"
        }))
        .expect("json should serialize"),
    );

    assert_eq!(
        resolve_error_message(500, None, Some(body_base64.as_str())),
        Some("upstream exploded".to_string()),
    );
}

#[test]
fn decode_body_for_storage_extracts_connect_json_error_frames() {
    let payload = br#"{"error":{"code":"resource_exhausted","message":"quota exhausted"}}"#;
    let mut framed = Vec::new();
    framed.push(2);
    framed.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    framed.extend_from_slice(payload);
    let body_base64 = base64::engine::general_purpose::STANDARD.encode(framed);

    assert_eq!(
        decode_body_for_storage(Some(body_base64.as_str())),
        Some(json!({
            "error": {
                "code": "resource_exhausted",
                "message": "quota exhausted",
                "type": "resource_exhausted"
            }
        }))
    );
}

#[test]
fn parse_sse_body_for_storage_handles_crlf_and_cr_line_endings() {
    let sse_body = concat!(
        "data: {\"id\":\"chunk-1\"}\r\n",
        "\r\n",
        "data: {\"id\":\"chunk-2\"}\r",
        "\r",
        "data: [DONE]\r",
    );

    assert_eq!(
        parse_sse_body_for_storage(sse_body),
        Some(json!({
            "chunks": [
                {"id": "chunk-1"},
                {"id": "chunk-2"}
            ],
            "metadata": {
                "stream": true,
                "total_chunks": 2,
                "stored_chunks": 2,
                "content_length": sse_body.len(),
                "has_completion": true
            }
        })),
    );
}

#[test]
fn parse_sse_body_for_storage_reports_bad_event_before_valid_terminal() {
    let body = concat!(
        "data: {\"tools\":[}\n\n",
        "data: {\"type\":\"response.completed\"}\n\n",
    );
    let parsed = parse_sse_body_for_storage(body).unwrap();
    assert_eq!(parsed["metadata"]["dropped_chunks"], 1);
    assert_eq!(parsed["metadata"]["first_parse_error"]["chunk_index"], 0);
    assert!(parsed["metadata"]["first_parse_error"]["message"].is_string());
    assert_eq!(parsed["chunks"][0]["type"], "response.completed");
    assert!(parsed.get("raw_response").is_none());
}

#[test]
fn extract_token_counts_from_value_handles_crlf_and_cr_sse_text() {
    let sse_body = concat!(
        "event: response.created\r\n",
        "data: {\"type\":\"response.created\"}\r\n",
        "\r\n",
        "event: response.completed\r",
        "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":3,\"input_tokens_details\":{\"cached_tokens\":2,\"cached_creation_tokens\":1},\"output_tokens\":5,\"total_tokens\":8}}}\r",
        "\r",
        "data: [DONE]\r",
    );

    assert_eq!(
        extract_token_counts_from_value(&Value::String(sse_body.to_string())),
        Some((3, 5, 8)),
    );
}
