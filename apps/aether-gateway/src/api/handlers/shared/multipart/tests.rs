use super::{
    find_multipart_boundary, find_multipart_boundary_after_crlf, parse_multipart_boundary,
    MAX_MULTIPART_BOUNDARY_BYTES, MAX_MULTIPART_PARTS, MAX_MULTIPART_PART_HEADER_BYTES,
};

#[test]
fn accepts_token_boundary_and_optional_quotes() {
    assert_eq!(
        parse_multipart_boundary("Multipart/Form-Data; boundary=----WebKitFormBoundaryabc123")
            .as_deref(),
        Some("----WebKitFormBoundaryabc123")
    );
    assert_eq!(
        parse_multipart_boundary("multipart/form-data; boundary=\"quoted-boundary\"").as_deref(),
        Some("quoted-boundary")
    );
}

#[test]
fn rejects_non_token_control_quote_and_oversized_boundaries() {
    for content_type in [
        "multipart/form-data; boundary=",
        "multipart/form-data; boundary=bad boundary",
        "multipart/form-data; boundary=\"bad;boundary\"",
        "multipart/form-data; boundary=bad\r\nvalue",
        "multipart/form-data; boundary=bad\"quote",
        "multipart/form-data; boundary=\"unterminated",
        "multipart/form-data; foo",
        "multipart/form-data; foo=\"unterminated; boundary=valid",
        "multipart/form-data; boundary=valid trailing",
    ] {
        assert!(
            parse_multipart_boundary(content_type).is_none(),
            "{content_type:?}"
        );
    }

    let oversized = "a".repeat(MAX_MULTIPART_BOUNDARY_BYTES + 1);
    assert!(
        parse_multipart_boundary(&format!("multipart/form-data; boundary={oversized}")).is_none()
    );
}

#[test]
fn rejects_duplicate_boundary_parameters() {
    for content_type in [
        "multipart/form-data; boundary=first; boundary=second",
        "multipart/form-data; boundary=first; BOUNDARY=second",
    ] {
        assert!(
            parse_multipart_boundary(content_type).is_none(),
            "duplicate boundary parameters must be rejected: {content_type}"
        );
    }
}

#[test]
fn accepts_quoted_unknown_parameters_with_semicolons() {
    assert_eq!(
        parse_multipart_boundary("multipart/form-data; note=\"semi;colon\"; boundary=quoted-token")
            .as_deref(),
        Some("quoted-token")
    );
}

#[test]
fn rejects_escaped_boundary_and_duplicate_unknown_parameters() {
    for content_type in [
        "multipart/form-data; boundary=\"escaped\\\"token\"",
        "multipart/form-data; note=one; NOTE=two; boundary=token",
        "multipart/form-data; note=\"unterminated; boundary=token",
        "multipart/form-data; note=\"closed\"trailing; boundary=token",
    ] {
        assert!(
            parse_multipart_boundary(content_type).is_none(),
            "malformed content type must be rejected: {content_type:?}"
        );
    }
}

#[test]
fn rejects_non_multipart_media_types() {
    assert!(parse_multipart_boundary("application/json; boundary=abc").is_none());
    assert!(parse_multipart_boundary("x-multipart/form-data; boundary=abc").is_none());
}

#[test]
fn multipart_metadata_limits_remain_bounded() {
    assert_eq!(MAX_MULTIPART_PARTS, 128);
    assert_eq!(MAX_MULTIPART_PART_HEADER_BYTES, 64 * 1024);
}

#[test]
fn boundary_scanner_ignores_embedded_markers_and_invalid_suffixes() {
    let delimiter = b"--boundary";
    let payload = b"prefix\r\n--boundaryX\r\nmore\r\n--boundary\r\n";
    assert_eq!(
        find_multipart_boundary_after_crlf(payload, delimiter),
        Some(payload.len() - delimiter.len() - 2)
    );
    assert_eq!(
        find_multipart_boundary(b"payload--boundary\r\n", delimiter),
        None
    );
    assert_eq!(find_multipart_boundary(b"--boundaryX\r\n", delimiter), None);
    assert_eq!(
        find_multipart_boundary_after_crlf(b"payload\r\n--boundaryX\r\n", delimiter),
        None
    );
}
