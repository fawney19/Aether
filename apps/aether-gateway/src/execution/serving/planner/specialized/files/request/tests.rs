use super::normalize_gemini_file_name_from_path;

#[test]
fn normalizes_supported_gemini_file_object_paths() {
    assert_eq!(
        normalize_gemini_file_name_from_path("/v1beta/files/file-123"),
        Some("files/file-123".to_string())
    );
    assert_eq!(
        normalize_gemini_file_name_from_path("/v1beta/files/file-123:download"),
        Some("files/file-123".to_string())
    );
    assert_eq!(
        normalize_gemini_file_name_from_path("/v1beta/files/files/abc-123"),
        Some("files/abc-123".to_string())
    );
    assert_eq!(normalize_gemini_file_name_from_path("/v1beta/files"), None);
}
