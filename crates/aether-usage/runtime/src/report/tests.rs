use std::collections::BTreeMap;

use aether_contracts::ExecutionStreamTerminalSummary;
use aether_data_contracts::repository::{
    gemini_file_mappings::{
        GEMINI_FILE_MAPPING_MAX_DISPLAY_NAME_CHARS, GEMINI_FILE_MAPPING_MAX_FILE_NAME_CHARS,
        GEMINI_FILE_MAPPING_MAX_MIME_TYPE_CHARS,
    },
    usage::UsageBodyCaptureState,
};
use base64::Engine as _;
use serde_json::json;

use super::{
    extract_gemini_file_mapping_entries, gemini_file_mapping_cache_key,
    infer_internal_finalize_signature, is_local_ai_stream_report_kind,
    is_local_ai_sync_report_kind, normalize_gemini_file_name, report_request_id,
    resolve_internal_finalize_route, should_handle_local_stream_report,
    should_handle_local_sync_report, stream_report_represents_failure,
    sync_report_represents_failure, GatewayStreamReportRequest, GatewaySyncReportRequest,
    GeminiFileMappingEntry, InternalFinalizeRoute,
};

fn sample_sync_report(report_kind: &str, status_code: u16) -> GatewaySyncReportRequest {
    GatewaySyncReportRequest {
        trace_id: "trace-123".to_string(),
        report_kind: report_kind.to_string(),
        report_context: None,
        status_code,
        headers: BTreeMap::new(),
        body_json: None,
        client_body_json: None,
        body_base64: None,
        telemetry: None,
    }
}

fn sample_sync_report_with_context(
    report_kind: &str,
    report_context: serde_json::Value,
) -> GatewaySyncReportRequest {
    GatewaySyncReportRequest {
        trace_id: "trace-123".to_string(),
        report_kind: report_kind.to_string(),
        report_context: Some(report_context),
        status_code: 200,
        headers: BTreeMap::new(),
        body_json: None,
        client_body_json: None,
        body_base64: None,
        telemetry: None,
    }
}

fn sample_stream_report(report_kind: &str, status_code: u16) -> GatewayStreamReportRequest {
    GatewayStreamReportRequest {
        trace_id: "trace-stream-123".to_string(),
        report_kind: report_kind.to_string(),
        report_context: None,
        status_code,
        headers: BTreeMap::new(),
        provider_body_base64: None,
        provider_body_state: None,
        client_body_base64: None,
        client_body_state: None,
        terminal_summary: None,
        telemetry: None,
    }
}

#[test]
fn classifies_local_ai_sync_report_kinds() {
    assert!(is_local_ai_sync_report_kind(
        "openai_video_create_sync_success"
    ));
    assert!(is_local_ai_sync_report_kind(
        "openai_responses_compact_sync_success"
    ));
    assert!(is_local_ai_sync_report_kind(
        "openai_responses_compact_sync_error"
    ));
    assert!(is_local_ai_sync_report_kind("openai_image_sync_success"));
    assert!(is_local_ai_sync_report_kind("openai_search_sync_success"));
    assert!(is_local_ai_sync_report_kind("openai_memories_sync_success"));
    assert!(is_local_ai_sync_report_kind("openai_image_sync_error"));
    assert!(is_local_ai_sync_report_kind(
        "openai_embedding_sync_success"
    ));
    assert!(is_local_ai_sync_report_kind("openai_embedding_sync_error"));
    assert!(is_local_ai_sync_report_kind(
        "gemini_embedding_sync_success"
    ));
    assert!(is_local_ai_sync_report_kind("gemini_files_delete_mapping"));
    assert!(!is_local_ai_sync_report_kind("unknown_sync_kind"));
}

#[test]
fn classifies_local_ai_stream_report_kinds() {
    assert!(is_local_ai_stream_report_kind("openai_chat_stream_success"));
    assert!(is_local_ai_stream_report_kind(
        "openai_responses_compact_stream_success"
    ));
    assert!(!is_local_ai_stream_report_kind("openai_chat_stream_error"));
}

#[test]
fn treats_openai_video_delete_404_success_as_non_failure() {
    let payload = sample_sync_report("openai_video_delete_sync_success", 404);
    assert!(!sync_report_represents_failure(&payload, None));
}

#[test]
fn detects_sync_report_failure_from_status_kind_error_type_or_body() {
    let status_payload = sample_sync_report("openai_chat_sync_success", 500);
    assert!(sync_report_represents_failure(&status_payload, None));

    let kind_payload = sample_sync_report("openai_chat_sync_error", 200);
    assert!(sync_report_represents_failure(&kind_payload, None));

    let error_type_payload = sample_sync_report("openai_chat_sync_success", 200);
    assert!(sync_report_represents_failure(
        &error_type_payload,
        Some("authentication_error")
    ));

    let mut error_body_payload = sample_sync_report("openai_chat_sync_success", 200);
    error_body_payload.body_json = Some(json!({"error": {"message": "bad request"}}));
    assert!(sync_report_represents_failure(&error_body_payload, None));

    let mut null_error_payload = sample_sync_report("openai_chat_sync_success", 200);
    null_error_payload.body_json = Some(json!({"error": null}));
    assert!(!sync_report_represents_failure(&null_error_payload, None));

    let success_payload = sample_sync_report("openai_chat_sync_success", 200);
    assert!(!sync_report_represents_failure(&success_payload, None));
}

#[test]
fn detects_stream_report_failure_from_terminal_summary_error() {
    let mut payload = sample_stream_report("openai_responses_stream_success", 200);
    payload.terminal_summary = Some(ExecutionStreamTerminalSummary {
        observed_finish: true,
        parser_error: Some("policy failure".to_string()),
        ..ExecutionStreamTerminalSummary::default()
    });

    assert!(stream_report_represents_failure(&payload));
}

#[test]
fn detects_openai_responses_stream_missing_terminal_from_captured_sse() {
    let provider_sse = concat!(
        "event: response.created\n",
        "data: {\"type\":\"response.created\"}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"hello\"}\n\n"
    );
    let mut payload = sample_stream_report("openai_responses_stream_success", 200);
    payload.report_context = Some(json!({
        "client_api_format": "openai:responses",
        "provider_api_format": "openai:responses"
    }));
    payload.provider_body_base64 =
        Some(base64::engine::general_purpose::STANDARD.encode(provider_sse.as_bytes()));
    payload.provider_body_state = Some(UsageBodyCaptureState::Inline);

    assert!(stream_report_represents_failure(&payload));
    assert!(super::stream_report_missing_terminal_event(&payload));
}

#[test]
fn accepts_openai_responses_stream_completed_from_captured_sse() {
    let provider_sse = concat!(
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\"}}\n\n"
    );
    let mut payload = sample_stream_report("openai_responses_stream_success", 200);
    payload.report_context = Some(json!({
        "client_api_format": "openai:responses",
        "provider_api_format": "openai:responses"
    }));
    payload.provider_body_base64 =
        Some(base64::engine::general_purpose::STANDARD.encode(provider_sse.as_bytes()));
    payload.provider_body_state = Some(UsageBodyCaptureState::Inline);

    assert!(!stream_report_represents_failure(&payload));
    assert!(!super::stream_report_missing_terminal_event(&payload));
}

#[test]
fn accepts_terminal_summary_completion_when_captured_sse_is_truncated_before_terminal() {
    let provider_sse = concat!(
        "event: response.created\n",
        "data: {\"type\":\"response.created\"}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"hello\"}\n\n"
    );
    let mut payload = sample_stream_report("openai_responses_stream_success", 200);
    payload.report_context = Some(json!({
        "client_api_format": "openai:responses",
        "provider_api_format": "openai:responses"
    }));
    payload.provider_body_base64 =
        Some(base64::engine::general_purpose::STANDARD.encode(provider_sse.as_bytes()));
    payload.provider_body_state = Some(UsageBodyCaptureState::Truncated);
    payload.terminal_summary = Some(ExecutionStreamTerminalSummary {
        observed_finish: true,
        ..ExecutionStreamTerminalSummary::default()
    });

    assert!(!stream_report_represents_failure(&payload));
    assert!(!super::stream_report_missing_terminal_event(&payload));
}

#[test]
fn ignores_missing_terminal_from_truncated_captured_sse_without_summary() {
    let provider_sse = concat!(
        "event: response.created\n",
        "data: {\"type\":\"response.created\"}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"hello\"}\n\n"
    );
    let mut payload = sample_stream_report("openai_responses_stream_success", 200);
    payload.report_context = Some(json!({
        "client_api_format": "openai:responses",
        "provider_api_format": "openai:responses"
    }));
    payload.provider_body_base64 =
        Some(base64::engine::general_purpose::STANDARD.encode(provider_sse.as_bytes()));
    payload.provider_body_state = Some(UsageBodyCaptureState::Truncated);

    assert!(!stream_report_represents_failure(&payload));
    assert!(!super::stream_report_missing_terminal_event(&payload));
}

#[test]
fn accepts_completed_openai_responses_provider_with_rewritten_openai_chat_client_stream() {
    let provider_sse = concat!(
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\"}}\n\n"
    );
    let client_sse = concat!(
        "data: {\"object\":\"chat.completion.chunk\",\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n"
    );
    let mut payload = sample_stream_report("openai_chat_stream_success", 200);
    payload.report_context = Some(json!({
        "client_api_format": "openai:chat",
        "provider_api_format": "openai:responses",
        "provider_stream_event_api_format": "openai:responses"
    }));
    payload.provider_body_base64 =
        Some(base64::engine::general_purpose::STANDARD.encode(provider_sse.as_bytes()));
    payload.provider_body_state = Some(UsageBodyCaptureState::Inline);
    payload.client_body_base64 =
        Some(base64::engine::general_purpose::STANDARD.encode(client_sse.as_bytes()));
    payload.client_body_state = Some(UsageBodyCaptureState::Inline);

    assert!(!stream_report_represents_failure(&payload));
    assert!(!super::stream_report_missing_terminal_event(&payload));
}

#[test]
fn infers_internal_finalize_signature_from_context_or_report_kind() {
    let from_context = sample_sync_report_with_context(
        "unknown_sync_finalize",
        json!({"client_api_format": "gemini:video"}),
    );
    assert_eq!(
        infer_internal_finalize_signature(&from_context),
        Some("gemini:video".to_string())
    );

    let from_report_kind =
        sample_sync_report_with_context("openai_video_create_sync_finalize", json!({}));
    assert_eq!(
        infer_internal_finalize_signature(&from_report_kind),
        Some("openai:video".to_string())
    );

    let from_image_report_kind =
        sample_sync_report_with_context("openai_image_sync_finalize", json!({}));
    assert_eq!(
        infer_internal_finalize_signature(&from_image_report_kind),
        Some("openai:image".to_string())
    );

    let from_compact_report_kind =
        sample_sync_report_with_context("openai_responses_compact_sync_finalize", json!({}));
    assert_eq!(
        infer_internal_finalize_signature(&from_compact_report_kind),
        Some("openai:responses:compact".to_string())
    );

    let from_search_report_kind =
        sample_sync_report_with_context("openai_search_sync_finalize", json!({}));
    assert_eq!(
        infer_internal_finalize_signature(&from_search_report_kind),
        Some("openai:search".to_string())
    );

    let unknown = sample_sync_report("unknown_sync_finalize", 200);
    assert_eq!(infer_internal_finalize_signature(&unknown), None);
}

#[test]
fn resolves_internal_finalize_route_for_supported_signatures() {
    assert_eq!(
        resolve_internal_finalize_route("openai:search"),
        Some(InternalFinalizeRoute {
            public_path: "/v1/alpha/search",
            route_family: "openai",
            route_kind: "search",
        })
    );
    assert_eq!(
        resolve_internal_finalize_route("openai:responses:compact"),
        Some(InternalFinalizeRoute {
            public_path: "/v1/responses/compact",
            route_family: "openai",
            route_kind: "responses:compact",
        })
    );
    assert_eq!(resolve_internal_finalize_route("openai:compact"), None);
    assert_eq!(
        resolve_internal_finalize_route("gemini:video"),
        Some(InternalFinalizeRoute {
            public_path: "/v1beta/models",
            route_family: "gemini",
            route_kind: "video",
        })
    );
    assert_eq!(
        resolve_internal_finalize_route("openai:image"),
        Some(InternalFinalizeRoute {
            public_path: "/v1/images/generations",
            route_family: "openai",
            route_kind: "image",
        })
    );
    assert_eq!(resolve_internal_finalize_route("unknown:kind"), None);
}

#[test]
fn normalizes_gemini_file_names() {
    assert_eq!(
        normalize_gemini_file_name("abc123"),
        Some("files/abc123".to_string())
    );
    assert_eq!(
        normalize_gemini_file_name("files/abc123"),
        Some("files/abc123".to_string())
    );
    assert_eq!(normalize_gemini_file_name("   "), None);
    assert!(normalize_gemini_file_name(
        &"x".repeat(GEMINI_FILE_MAPPING_MAX_FILE_NAME_CHARS - "files/".len())
    )
    .is_some());
    assert_eq!(
        normalize_gemini_file_name(
            &"x".repeat(GEMINI_FILE_MAPPING_MAX_FILE_NAME_CHARS - "files/".len() + 1)
        ),
        None
    );
}

#[test]
fn builds_gemini_file_mapping_cache_keys() {
    assert_eq!(
        gemini_file_mapping_cache_key("files/abc123"),
        "gemini_files:key:files/abc123"
    );
}

#[test]
fn extracts_gemini_file_mapping_entries_from_supported_shapes() {
    let payload = GatewaySyncReportRequest {
        trace_id: "trace-123".to_string(),
        report_kind: "gemini_files_store_mapping".to_string(),
        report_context: None,
        status_code: 200,
        headers: BTreeMap::new(),
        body_json: Some(json!({
            "name": "abc123",
            "displayName": "root-name",
            "file": {
                "name": "files/def456",
                "mimeType": "image/png"
            },
            "files": [
                {
                    "name": "abc123",
                    "display_name": "deduped"
                },
                {
                    "name": "ghi789",
                    "display_name": "third"
                }
            ]
        })),
        client_body_json: None,
        body_base64: None,
        telemetry: None,
    };

    let entries = extract_gemini_file_mapping_entries(&payload);
    assert_eq!(
        entries,
        vec![
            GeminiFileMappingEntry {
                file_name: "files/abc123".to_string(),
                display_name: Some("root-name".to_string()),
                mime_type: None,
            },
            GeminiFileMappingEntry {
                file_name: "files/def456".to_string(),
                display_name: None,
                mime_type: Some("image/png".to_string()),
            },
            GeminiFileMappingEntry {
                file_name: "files/ghi789".to_string(),
                display_name: Some("third".to_string()),
                mime_type: None,
            }
        ]
    );
}

#[test]
fn extracts_gemini_file_mapping_entries_from_base64_json_body() {
    let encoded_body = base64::engine::general_purpose::STANDARD.encode(
        serde_json::to_vec(&json!({
            "name": "base64-file"
        }))
        .expect("json should encode"),
    );
    let payload = GatewaySyncReportRequest {
        trace_id: "trace-123".to_string(),
        report_kind: "gemini_files_store_mapping".to_string(),
        report_context: None,
        status_code: 200,
        headers: BTreeMap::from([(
            "content-type".to_string(),
            "application/json; charset=utf-8".to_string(),
        )]),
        body_json: None,
        client_body_json: None,
        body_base64: Some(encoded_body),
        telemetry: None,
    };

    let entries = extract_gemini_file_mapping_entries(&payload);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].file_name, "files/base64-file");
}

#[test]
fn gemini_mapping_extraction_drops_oversized_persisted_metadata() {
    let payload = GatewaySyncReportRequest {
        trace_id: "trace-oversized-metadata".to_string(),
        report_kind: "gemini_files_store_mapping".to_string(),
        report_context: None,
        status_code: 200,
        headers: BTreeMap::new(),
        body_json: Some(json!({
            "name": "safe-file",
            "displayName": "d".repeat(GEMINI_FILE_MAPPING_MAX_DISPLAY_NAME_CHARS + 1),
            "mimeType": "m".repeat(GEMINI_FILE_MAPPING_MAX_MIME_TYPE_CHARS + 1),
        })),
        client_body_json: None,
        body_base64: None,
        telemetry: None,
    };

    let entries = extract_gemini_file_mapping_entries(&payload);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].file_name, "files/safe-file");
    assert_eq!(entries[0].display_name, None);
    assert_eq!(entries[0].mime_type, None);
}

#[test]
fn reads_report_request_id_from_context() {
    assert_eq!(
        report_request_id(Some(&json!({"request_id": "req-123"}))),
        "req-123"
    );
    assert_eq!(report_request_id(Some(&json!({"request_id": "   "}))), "-");
    assert_eq!(report_request_id(None), "-");
}

#[test]
fn decides_when_local_sync_report_should_be_handled() {
    assert!(should_handle_local_sync_report(
        Some(&json!({
            "request_id": "req-123",
            "provider_id": "provider-123",
            "endpoint_id": "endpoint-123",
            "key_id": "key-123"
        })),
        "openai_chat_sync_success"
    ));
    assert!(should_handle_local_sync_report(
        Some(&json!({
            "request_id": "req-123",
            "provider_id": "provider-123",
            "endpoint_id": "endpoint-123",
            "key_id": "key-123"
        })),
        "openai_image_sync_success"
    ));
    assert!(!should_handle_local_sync_report(
        Some(&json!({"request_id": "req-123"})),
        "openai_chat_sync_success"
    ));
    assert!(!should_handle_local_sync_report(
        Some(&json!({
            "request_id": "req-123",
            "provider_id": "provider-123",
            "endpoint_id": "endpoint-123",
            "key_id": "key-123"
        })),
        "unknown_sync_kind"
    ));
}

#[test]
fn decides_when_local_stream_report_should_be_handled() {
    assert!(should_handle_local_stream_report(
        Some(&json!({
            "request_id": "req-123",
            "provider_id": "provider-123",
            "endpoint_id": "endpoint-123",
            "key_id": "key-123"
        })),
        "openai_chat_stream_success"
    ));
    assert!(!should_handle_local_stream_report(
        Some(&json!({
            "request_id": "req-123",
            "provider_id": "provider-123",
            "endpoint_id": "endpoint-123",
            "key_id": "key-123"
        })),
        "openai_chat_stream_error"
    ));
}

#[test]
fn bounded_report_body_decode_rejects_oversized_encoded_values_before_allocation() {
    let encoded = "A".repeat(
        super::MAX_INTERNAL_REPORT_BODY_BYTES
            .div_ceil(3)
            .saturating_mul(4)
            .saturating_add(4),
    );
    let error = super::decode_internal_report_body_base64(&encoded)
        .expect_err("oversized report body must be rejected before decoding");
    assert!(error.contains("internal report body exceeds"));
}

#[test]
fn bounded_report_body_decode_preserves_empty_and_valid_payloads() {
    assert!(super::decode_internal_report_body_base64("")
        .expect("empty report body should decode")
        .is_empty());
    let encoded = base64::engine::general_purpose::STANDARD.encode(b"report-body");
    assert_eq!(
        super::decode_internal_report_body_base64(&encoded).expect("valid body should decode"),
        b"report-body"
    );
}
