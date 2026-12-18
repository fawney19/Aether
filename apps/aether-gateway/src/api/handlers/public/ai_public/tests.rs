use super::{
    build_ai_public_error_response, build_ai_public_upstream_error_response,
    build_gemini_file_mapping_payload, gemini_video_task_error_projection, parse_multipart_fields,
    parse_openai_image_validation_input, validate_claude_count_tokens_request,
    validate_openai_image_n, OpenAiImageOperation, StoredGeminiFileMapping,
    AI_PUBLIC_UPSTREAM_ERROR_DETAIL, CLAUDE_COUNT_TOKENS_BODY_REQUIRED_DETAIL,
    CLAUDE_COUNT_TOKENS_INVALID_JSON_DETAIL, CLAUDE_COUNT_TOKENS_MESSAGES_REQUIRED_DETAIL,
    CLAUDE_COUNT_TOKENS_MODEL_REQUIRED_DETAIL, MAX_MULTIPART_PARTS,
    MAX_MULTIPART_PART_HEADER_BYTES, OPENAI_IMAGE_INVALID_MULTIPART_DETAIL,
};
use aether_data_contracts::repository::video_tasks::{StoredVideoTask, VideoTaskStatus};
use axum::body::{to_bytes, Body, Bytes};
use axum::http::StatusCode;
use serde_json::json;

#[tokio::test]
async fn ai_public_server_errors_do_not_expose_internal_details() {
    let response = build_ai_public_error_response(
        StatusCode::INTERNAL_SERVER_ERROR,
        "database connection failed: password=internal-secret",
    );

    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("error response body should read");
    let payload: serde_json::Value =
        serde_json::from_slice(&body).expect("error response should be JSON");
    assert_eq!(payload["detail"], "Service temporarily unavailable");
    assert!(!String::from_utf8_lossy(&body).contains("internal-secret"));
}

#[tokio::test]
async fn ai_public_upstream_errors_discard_the_upstream_response_body() {
    let upstream_response = axum::http::Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .body(Body::from(
            r#"{"error":{"message":"Bearer upstream-secret at https://internal.test"}}"#,
        ))
        .expect("upstream response should build");

    let response = build_ai_public_upstream_error_response(upstream_response, "test_operation");

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("projected response body should read");
    let payload: serde_json::Value =
        serde_json::from_slice(&body).expect("projected response should be JSON");
    assert_eq!(payload["detail"], AI_PUBLIC_UPSTREAM_ERROR_DETAIL);
    let body = String::from_utf8_lossy(&body);
    for secret in ["upstream-secret", "Bearer", "internal.test"] {
        assert!(!body.contains(secret));
    }
}

#[test]
fn gemini_video_error_projection_discards_historical_sensitive_diagnostics() {
    let mut task = StoredVideoTask::new(
        "task-1".to_string(),
        Some("short-1".to_string()),
        "request-1".to_string(),
        Some("user-1".to_string()),
        None,
        None,
        None,
        Some("operations/upstream-1".to_string()),
        Some("provider-1".to_string()),
        Some("endpoint-1".to_string()),
        Some("key-1".to_string()),
        Some("gemini:video".to_string()),
        Some("gemini:video".to_string()),
        false,
        Some("veo-3".to_string()),
        None,
        None,
        None,
        None,
        None,
        None,
        VideoTaskStatus::Failed,
        100,
        None,
        0,
        10,
        None,
        1,
        360,
        1,
        Some(1),
        Some(2),
        2,
        Some("provider_error".to_string()),
        None,
        None,
        None,
    )
    .expect("task should be valid");
    task.error_code =
        Some("Authorization: Bearer code-secret at https://internal.test/?key=secret".to_string());
    task.error_message = Some(
        "Authorization: Bearer message-secret at https://internal.test/?token=secret".to_string(),
    );

    let payload = gemini_video_task_error_projection(&task);

    assert_eq!(payload["code"], "provider_error");
    assert_eq!(payload["message"], "Video generation failed");
    let encoded = payload.to_string();
    for sensitive in ["Bearer", "code-secret", "message-secret", "internal.test"] {
        assert!(!encoded.contains(sensitive));
    }
}

#[test]
fn gemini_file_payload_formats_millisecond_timestamps_as_milliseconds() {
    let mapping = StoredGeminiFileMapping::new(
        "mapping-1".to_string(),
        "files/file-1".to_string(),
        "key-1".to_string(),
        1_710_000_123_456,
        1_710_003_723,
    )
    .expect("mapping should be valid");

    let payload = build_gemini_file_mapping_payload(&mapping);

    assert_eq!(payload["createTime"], "2024-03-09T16:02:03.456Z");
}

#[test]
fn count_tokens_validation_rejects_only_structurally_invalid_requests() {
    assert_eq!(
        validate_claude_count_tokens_request(None),
        Err(CLAUDE_COUNT_TOKENS_BODY_REQUIRED_DETAIL)
    );
    assert_eq!(
        validate_claude_count_tokens_request(Some(&Bytes::from_static(b"{"))),
        Err(CLAUDE_COUNT_TOKENS_INVALID_JSON_DETAIL)
    );
    assert_eq!(
        validate_claude_count_tokens_request(Some(&Bytes::from_static(br#"{"messages":[]}"#,))),
        Err(CLAUDE_COUNT_TOKENS_MODEL_REQUIRED_DETAIL)
    );
    assert_eq!(
        validate_claude_count_tokens_request(Some(&Bytes::from_static(
            br#"{"model":"claude-sonnet-4-5"}"#,
        ))),
        Err(CLAUDE_COUNT_TOKENS_MESSAGES_REQUIRED_DETAIL)
    );
    assert_eq!(
        validate_claude_count_tokens_request(Some(&Bytes::from_static(
            br#"{"model":"claude-sonnet-4-5","messages":[],"tools":[{"name":"x"}]}"#,
        ))),
        Ok(())
    );
}

#[test]
fn image_validation_accepts_custom_model_name() {
    let body =
        Bytes::from_static(br#"{"model":" Custom/Image-Model:V1 ","prompt":"draw an image"}"#);

    let validation = parse_openai_image_validation_input(
        OpenAiImageOperation::Generate,
        Some("application/json"),
        &body,
    )
    .expect("custom image model should validate");

    assert_eq!(validation.model.as_deref(), Some("Custom/Image-Model:V1"));
}

#[test]
fn image_validation_accepts_multipart_with_mixed_case_boundary() {
    let boundary = "------------------------OYNWsMZCt0ILTwn8naP4Gb";
    let body = Bytes::from(format!(
        concat!(
            "--{boundary}\r\n",
            "Content-Disposition: form-data; name=\"model\"\r\n\r\n",
            "gpt-image-2\r\n",
            "--{boundary}\r\n",
            "Content-Disposition: form-data; name=\"prompt\"\r\n\r\n",
            "edit this image\r\n",
            "--{boundary}\r\n",
            "Content-Disposition: form-data; name=\"image\"; filename=\"image.jpg\"\r\n",
            "Content-Type: image/jpeg\r\n\r\n",
            "image-bytes\r\n",
            "--{boundary}--\r\n"
        ),
        boundary = boundary,
    ));

    let validation = parse_openai_image_validation_input(
        OpenAiImageOperation::Edit,
        Some(&format!("multipart/form-data; boundary={boundary}")),
        &body,
    )
    .expect("multipart image edit should validate");

    assert_eq!(validation.model.as_deref(), Some("gpt-image-2"));
    assert_eq!(validation.prompt.as_deref(), Some("edit this image"));
    assert_eq!(validation.image_count, 1);
}

#[test]
fn image_validation_rejects_malformed_or_oversized_multipart_boundaries() {
    let body = Bytes::from_static(b"not-a-multipart-body");
    for content_type in [
            "multipart/form-data; boundary=bad boundary",
            "multipart/form-data; boundary=bad\"quote",
            "multipart/form-data; boundary=\"unterminated",
            "multipart/form-data; boundary=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ] {
            assert!(matches!(
                parse_openai_image_validation_input(
                    OpenAiImageOperation::Generate,
                    Some(content_type),
                    &body,
                ),
                Err(OPENAI_IMAGE_INVALID_MULTIPART_DETAIL)
            ));
        }
}

#[test]
fn multipart_parser_caps_part_count_and_header_size() {
    let boundary = "bounded-parts";
    let mut accepted_body = Vec::new();
    for index in 0..MAX_MULTIPART_PARTS {
        accepted_body.extend_from_slice(
                format!(
                    "--{boundary}\r\nContent-Disposition: form-data; name=\"field-{index}\"\r\n\r\nvalue\r\n"
                )
                .as_bytes(),
            );
    }
    accepted_body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    assert_eq!(
        parse_multipart_fields(&accepted_body, boundary).len(),
        MAX_MULTIPART_PARTS
    );

    let mut body = Vec::new();
    for index in 0..(MAX_MULTIPART_PARTS + 1) {
        body.extend_from_slice(
                format!(
                    "--{boundary}\r\nContent-Disposition: form-data; name=\"field-{index}\"\r\n\r\nvalue\r\n"
                )
                .as_bytes(),
            );
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    assert!(parse_multipart_fields(&body, boundary).is_empty());

    let mut oversized_header =
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"field\"; x=\"")
            .into_bytes();
    oversized_header.extend(std::iter::repeat_n(b'x', MAX_MULTIPART_PART_HEADER_BYTES));
    oversized_header.extend_from_slice(format!("\"\r\n\r\nvalue\r\n--{boundary}--\r\n").as_bytes());
    assert!(parse_multipart_fields(&oversized_header, boundary).is_empty());
}

#[test]
fn multipart_parser_preserves_boundary_like_payload_and_fails_closed() {
    let boundary = "payload-boundary";
    let body = format!(
        concat!(
            "--{boundary}\r\n",
            "Content-Disposition: form-data; name=\"prompt\"\r\n\r\n",
            "prefix\r\n--{boundary}X\r\nsuffix--{boundary}\r\n",
            "--{boundary}--\r\n"
        ),
        boundary = boundary,
    );
    let fields = parse_multipart_fields(body.as_bytes(), boundary);
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].name, "prompt");
    assert_eq!(
        fields[0].data,
        format!("prefix\r\n--{boundary}X\r\nsuffix--{boundary}").into_bytes()
    );

    // A valid first part must not make a truncated second part appear
    // valid.  The only marker after the second part has an invalid
    // suffix and there is no closing boundary.
    let malformed = format!(
        concat!(
            "--{boundary}\r\n",
            "Content-Disposition: form-data; name=\"first\"\r\n\r\n",
            "ok\r\n",
            "--{boundary}\r\n",
            "Content-Disposition: form-data; name=\"second\"\r\n\r\n",
            "truncated\r\n--{boundary}X\r\n"
        ),
        boundary = boundary,
    );
    assert!(parse_multipart_fields(malformed.as_bytes(), boundary).is_empty());
}

#[test]
fn multipart_parser_does_not_extract_name_from_filename_and_rejects_duplicates() {
    let boundary = "header-parameters";
    let filename_only = format!(
        concat!(
            "--{boundary}\r\n",
            "Content-Disposition: form-data; filename=\"name=\\\"prompt\\\"\"\r\n\r\n",
            "attacker-value\r\n",
            "--{boundary}--\r\n"
        ),
        boundary = boundary,
    );
    assert!(parse_multipart_fields(filename_only.as_bytes(), boundary).is_empty());

    let duplicate_name = format!(
        concat!(
            "--{boundary}\r\n",
            "Content-Disposition: form-data; name=\"prompt\"; name=\"image\"\r\n\r\n",
            "ambiguous-value\r\n",
            "--{boundary}--\r\n"
        ),
        boundary = boundary,
    );
    assert!(parse_multipart_fields(duplicate_name.as_bytes(), boundary).is_empty());
}

#[test]
fn multipart_parser_rejects_garbage_after_closing_boundary() {
    let boundary = "closing-suffix";
    let body = format!(
        concat!(
            "--{boundary}\r\n",
            "Content-Disposition: form-data; name=\"prompt\"\r\n\r\n",
            "value\r\n",
            "--{boundary}--junk"
        ),
        boundary = boundary,
    );
    assert!(parse_multipart_fields(body.as_bytes(), boundary).is_empty());
}

#[test]
fn image_validation_applies_the_global_count_limit_before_model_mapping() {
    let openai_body = Bytes::from_static(br#"{"model":"gpt-image-2","prompt":"draw","n":2}"#);
    let openai_validation = parse_openai_image_validation_input(
        OpenAiImageOperation::Generate,
        Some("application/json"),
        &openai_body,
    )
    .expect("valid image payload should parse");

    assert!(validate_openai_image_n(&openai_validation).is_none());

    let grok_body =
        Bytes::from_static(br#"{"model":"grok-imagine-image-lite","prompt":"draw","n":4}"#);
    let grok_validation = parse_openai_image_validation_input(
        OpenAiImageOperation::Generate,
        Some("application/json"),
        &grok_body,
    )
    .expect("valid grok image payload should parse");

    assert!(validate_openai_image_n(&grok_validation).is_none());

    let alias_body =
        Bytes::from_static(br#"{"model":"production-image-alias","prompt":"draw","n":10}"#);
    let alias_validation = parse_openai_image_validation_input(
        OpenAiImageOperation::Generate,
        Some("application/json"),
        &alias_body,
    )
    .expect("valid image alias payload should parse");
    assert!(validate_openai_image_n(&alias_validation).is_none());

    let excessive_body =
        Bytes::from_static(br#"{"model":"production-image-alias","prompt":"draw","n":11}"#);
    let excessive_validation = parse_openai_image_validation_input(
        OpenAiImageOperation::Generate,
        Some("application/json"),
        &excessive_body,
    )
    .expect("image payload should parse before count validation");
    assert_eq!(
        validate_openai_image_n(&excessive_validation).as_deref(),
        Some("当前图片反代仅支持 n=1..10")
    );
}
