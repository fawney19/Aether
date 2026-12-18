use aether_data_contracts::repository::gemini_file_mappings::{
    GEMINI_FILE_MAPPING_MAX_DISPLAY_NAME_CHARS, GEMINI_FILE_MAPPING_MAX_MIME_TYPE_CHARS,
};

use super::{
    admin_gemini_files_extract_file_part, MAX_MULTIPART_PARTS, MAX_MULTIPART_PART_HEADER_BYTES,
};

#[test]
fn multipart_upload_rejects_metadata_beyond_storage_limits() {
    let boundary = "metadata-limits";
    let oversized_filename = "f".repeat(GEMINI_FILE_MAPPING_MAX_DISPLAY_NAME_CHARS + 1);
    let oversized_mime_type = "m".repeat(GEMINI_FILE_MAPPING_MAX_MIME_TYPE_CHARS + 1);

    for (filename, mime_type, expected) in [
        (
            oversized_filename.as_str(),
            "application/octet-stream",
            "上传文件名超过长度上限",
        ),
        (
            "payload.bin",
            oversized_mime_type.as_str(),
            "上传文件 Content-Type 超过长度上限",
        ),
    ] {
        let body = format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {mime_type}\r\n\r\nfile-body\r\n--{boundary}--\r\n"
            );

        assert_eq!(
            admin_gemini_files_extract_file_part(body.as_bytes(), boundary),
            Err(expected.to_string())
        );
    }
}

#[test]
fn multipart_upload_rejects_excessive_part_count() {
    let boundary = "bounded-parts";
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

    assert_eq!(
        admin_gemini_files_extract_file_part(&body, boundary),
        Err("multipart part 数量超过上限".to_string())
    );
}

#[test]
fn multipart_upload_rejects_oversized_part_headers() {
    let boundary = "bounded-header";
    let mut body =
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; x=\"").into_bytes();
    body.extend(std::iter::repeat_n(b'x', MAX_MULTIPART_PART_HEADER_BYTES));
    body.extend_from_slice(format!("\"\r\n\r\nfile-body\r\n--{boundary}--\r\n").as_bytes());

    assert_eq!(
        admin_gemini_files_extract_file_part(&body, boundary),
        Err("multipart part 头部超过大小上限".to_string())
    );
}

#[test]
fn multipart_upload_preserves_boundary_like_payload() {
    let boundary = "payload-boundary";
    let body = format!(
        concat!(
            "--{boundary}\r\n",
            "Content-Disposition: form-data; name=\"file\"; filename=\"payload.bin\"\r\n",
            "Content-Type: application/octet-stream\r\n\r\n",
            "prefix\r\n--{boundary}X\r\nsuffix--{boundary}\r\n",
            "--{boundary}--\r\n"
        ),
        boundary = boundary,
    );

    let (_, mime_type, content) =
        admin_gemini_files_extract_file_part(body.as_bytes(), boundary).expect("file part");
    assert_eq!(mime_type, "application/octet-stream");
    assert_eq!(
        content,
        format!("prefix\r\n--{boundary}X\r\nsuffix--{boundary}").into_bytes()
    );
}

#[test]
fn multipart_upload_rejects_invalid_suffix_without_closing_boundary() {
    let boundary = "invalid-suffix";
    let body = format!(
        concat!(
            "--{boundary}\r\n",
            "Content-Disposition: form-data; name=\"file\"\r\n\r\n",
            "file-body\r\n--{boundary}X\r\n"
        ),
        boundary = boundary,
    );

    assert_eq!(
        admin_gemini_files_extract_file_part(body.as_bytes(), boundary),
        Err("multipart body 缺少结束边界".to_string())
    );
}

#[test]
fn multipart_upload_rejects_garbage_after_closing_boundary() {
    let boundary = "closing-suffix";
    let body = format!(
        concat!(
            "--{boundary}\r\n",
            "Content-Disposition: form-data; name=\"file\"\r\n\r\n",
            "file-body\r\n",
            "--{boundary}--junk"
        ),
        boundary = boundary,
    );

    assert!(admin_gemini_files_extract_file_part(body.as_bytes(), boundary).is_err());
}

#[test]
fn multipart_upload_validates_parts_after_file_before_returning() {
    let boundary = "trailing-invalid";
    let body = format!(
        concat!(
            "--{boundary}\r\n",
            "Content-Disposition: form-data; name=\"file\"\r\n\r\n",
            "file-body\r\n",
            "--{boundary}\r\n",
            "Content-Disposition: form-data; name=\"metadata\"\r\n\r\n",
            "metadata\r\n--{boundary}X\r\n"
        ),
        boundary = boundary,
    );

    assert_eq!(
        admin_gemini_files_extract_file_part(body.as_bytes(), boundary),
        Err("multipart body 缺少结束边界".to_string())
    );
}

#[test]
fn multipart_upload_parses_quoted_parameters_without_filename_confusion() {
    let boundary = "quoted-parameters";
    let body = format!(
            concat!(
                "--{boundary}\r\n",
                "Content-Disposition: form-data; filename=\"prefix; name=\\\"decoy\\\".bin\"; name=\"file\"\r\n",
                "Content-Type: application/octet-stream\r\n\r\n",
                "file-body\r\n",
                "--{boundary}--\r\n"
            ),
            boundary = boundary,
        );

    let (filename, _, content) =
        admin_gemini_files_extract_file_part(body.as_bytes(), boundary).expect("file part");
    assert_eq!(filename, "prefix; name=\"decoy\".bin");
    assert_eq!(content, b"file-body");
}

#[test]
fn multipart_upload_rejects_filename_embedded_name_and_duplicate_parameters() {
    let boundary = "ambiguous-parameters";
    for content_disposition in [
        "form-data; filename=\"name=\\\"file\\\"\"",
        "form-data; name=\"file\"; name=\"metadata\"",
        "form-data; name=\"file\"; filename=\"unterminated",
    ] {
        let body = format!(
            concat!(
                "--{boundary}\r\n",
                "Content-Disposition: {content_disposition}\r\n\r\n",
                "file-body\r\n",
                "--{boundary}--\r\n"
            ),
            boundary = boundary,
            content_disposition = content_disposition,
        );
        assert_eq!(
            admin_gemini_files_extract_file_part(body.as_bytes(), boundary),
            Err("multipart part 头部无效".to_string()),
            "header should be rejected: {content_disposition}"
        );
    }
}

#[test]
fn multipart_upload_rejects_duplicate_file_parts() {
    let boundary = "duplicate-file";
    let body = format!(
        concat!(
            "--{boundary}\r\n",
            "Content-Disposition: form-data; name=\"file\"\r\n\r\n",
            "first\r\n",
            "--{boundary}\r\n",
            "Content-Disposition: form-data; name=\"file\"\r\n\r\n",
            "second\r\n",
            "--{boundary}--\r\n"
        ),
        boundary = boundary,
    );

    assert_eq!(
        admin_gemini_files_extract_file_part(body.as_bytes(), boundary),
        Err("multipart body 包含多个 file 字段".to_string())
    );
}
