use super::parse_direct_request_body;
use axum::body::Bytes;
use axum::http::{header, Request};

#[test]
fn parse_direct_request_body_reads_zstd_encoded_json_body() {
    let (parts, _) = Request::builder()
        .method("POST")
        .uri("/v1/responses")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_ENCODING, "zstd")
        .body(())
        .expect("request should build")
        .into_parts();
    let encoded = zstd::stream::encode_all(br#"{"model":"gpt-5.4","stream":true}"#.as_slice(), 0)
        .expect("zstd body should encode");

    let (body_json, body_base64) =
        parse_direct_request_body(&parts, &Bytes::from(encoded)).expect("body should parse");

    assert_eq!(body_json["model"].as_str(), Some("gpt-5.4"));
    assert_eq!(body_json["stream"].as_bool(), Some(true));
    assert!(body_base64.is_none());
}
