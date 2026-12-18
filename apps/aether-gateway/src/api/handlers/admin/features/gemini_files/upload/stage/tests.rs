use std::collections::BTreeMap;

use aether_contracts::{ExecutionResult, ResponseBody};
use aether_data_contracts::repository::gemini_file_mappings::{
    GEMINI_FILE_MAPPING_MAX_DISPLAY_NAME_CHARS, GEMINI_FILE_MAPPING_MAX_FILE_NAME_CHARS,
    GEMINI_FILE_MAPPING_MAX_MIME_TYPE_CHARS,
};

use super::super::request::AdminGeminiFilesUploadRequest;
use super::{
    admin_gemini_files_execution_error_message, admin_gemini_files_execution_json_body,
    admin_gemini_files_upload_success_from_body,
};

fn sample_upload() -> AdminGeminiFilesUploadRequest {
    AdminGeminiFilesUploadRequest {
        display_name: "fallback.bin".to_string(),
        mime_type: "application/octet-stream".to_string(),
        body_bytes: vec![1],
        body_bytes_b64: "AQ==".to_string(),
    }
}

#[test]
fn gemini_upload_result_rejects_file_name_beyond_storage_limit() {
    let body = serde_json::json!({
        "file": {"name": "n".repeat(GEMINI_FILE_MAPPING_MAX_FILE_NAME_CHARS + 1)}
    });

    assert!(admin_gemini_files_upload_success_from_body(&body, &sample_upload()).is_none());
}

#[test]
fn gemini_upload_result_ignores_oversized_optional_metadata() {
    let body = serde_json::json!({
        "file": {
            "name": "files/safe",
            "displayName": "d".repeat(GEMINI_FILE_MAPPING_MAX_DISPLAY_NAME_CHARS + 1),
            "mimeType": "m".repeat(GEMINI_FILE_MAPPING_MAX_MIME_TYPE_CHARS + 1),
        }
    });

    let success = admin_gemini_files_upload_success_from_body(&body, &sample_upload())
        .expect("valid file name should remain usable");
    assert_eq!(success.display_name.as_deref(), Some("fallback.bin"));
    assert_eq!(
        success.mime_type.as_deref(),
        Some("application/octet-stream")
    );
}

#[test]
fn gemini_upload_result_rejects_oversized_base64_before_decode() {
    let encoded_limit = crate::execution::runtime::transport::maximum_base64_len_for_decoded_limit(
        super::MAX_GEMINI_UPLOAD_RESPONSE_JSON_BYTES,
    );
    let result = ExecutionResult {
        request_id: "gemini-upload-oversized".to_string(),
        candidate_id: None,
        status_code: 200,
        headers: BTreeMap::from([("content-type".to_string(), "application/json".to_string())]),
        response_observation: None,
        body: Some(ResponseBody {
            json_body: None,
            body_bytes_b64: Some("A".repeat(encoded_limit + 1)),
        }),
        telemetry: None,
        error: None,
    };

    assert!(admin_gemini_files_execution_json_body(&result).is_none());
}

#[test]
fn gemini_upload_error_message_is_bounded_without_splitting_utf8() {
    let message = format!("{}界", "x".repeat(crate::MAX_ERROR_BODY_BYTES));
    let result = ExecutionResult {
        request_id: "gemini-upload-oversized-error".to_string(),
        candidate_id: None,
        status_code: 500,
        headers: BTreeMap::new(),
        response_observation: None,
        body: Some(ResponseBody {
            json_body: Some(serde_json::json!({"error": {"message": message}})),
            body_bytes_b64: None,
        }),
        telemetry: None,
        error: None,
    };

    let detail = admin_gemini_files_execution_error_message(&result);
    assert_eq!(detail.len(), crate::MAX_ERROR_BODY_BYTES);
    assert!(detail.bytes().all(|byte| byte == b'x'));
}
