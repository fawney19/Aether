use super::{
    decoded_request_body_bytes, effective_client_ip, normalize_request_body_headers_and_bytes,
    request_origin_from_headers, request_origin_from_headers_and_remote_addr,
    request_origin_from_trusted_headers, should_skip_response_header, tls_fingerprint_from_headers,
    RequestBodyNormalizationError, RequestOrigin,
};

#[test]
fn upstream_response_header_filter_blocks_privileged_server_control_headers() {
    for name in [
        "set-cookie",
        "Set-Cookie",
        "x-aether-control-executed",
        "X-Aether-Future-Control",
        "Access-Control-Allow-Origin",
        "Access-Control-Allow-Credentials",
        "Access-Control-Expose-Headers",
        "Accept-CH",
        "Alt-Svc",
        "Authentication-Info",
        "Content-Security-Policy",
        "Content-Security-Policy-Report-Only",
        "Clear-Site-Data",
        "Content-Length",
        "Critical-CH",
        "NEL",
        "Proxy-Authentication-Info",
        "Referrer-Policy",
        "Refresh",
        "Report-To",
        "Reporting-Endpoints",
        "Strict-Transport-Security",
        "Timing-Allow-Origin",
        "X-Content-Type-Options",
        "X-Accel-Redirect",
        "x-accel-expires",
        "X-Sendfile",
        "X-Sendfile2",
        "X-Send-File",
        "X-HTTPD-Send-File",
        "X-LIGHTTPD-send-file",
        "X-LiteSpeed-Location",
        "X-Reproxy-URL",
    ] {
        assert!(
            should_skip_response_header(name),
            "upstream response header should be blocked: {name}"
        );
    }
    assert!(!should_skip_response_header("content-type"));
    assert!(!should_skip_response_header("x-proxy-timing"));
    // WWW-Authenticate is an end-to-end challenge used by legitimate
    // provider APIs (for example Bearer realm/error challenges). It is not
    // a proxy control header and must remain available to SDK clients.
    assert!(!should_skip_response_header("WWW-Authenticate"));
}
use flate2::{
    write::{DeflateEncoder, GzEncoder, ZlibEncoder},
    Compression,
};
use http::{HeaderMap, HeaderValue};
use serde_json::json;
use std::{
    io::Write,
    net::{IpAddr, Ipv4Addr, SocketAddr},
};

#[test]
fn trusted_request_origin_prefers_first_forwarded_for_ip() {
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-forwarded-for",
        HeaderValue::from_static(" 203.0.113.8, 10.0.0.1 "),
    );
    headers.insert("x-real-ip", HeaderValue::from_static("198.51.100.4"));
    headers.insert(
        http::header::USER_AGENT,
        HeaderValue::from_static("Claude-Code/1.0"),
    );

    assert_eq!(
        request_origin_from_trusted_headers(&headers),
        RequestOrigin {
            client_ip: Some("203.0.113.8".to_string()),
            user_agent: Some("Claude-Code/1.0".to_string()),
            forwarded_headers_trusted: true,
        }
    );
    assert_eq!(request_origin_from_headers(&headers).client_ip, None);
}

#[test]
fn effective_client_ip_ignores_forwarded_headers_from_untrusted_peers() {
    let mut headers = HeaderMap::new();
    headers.insert("x-real-ip", HeaderValue::from_static("198.51.100.4"));
    headers.insert("x-forwarded-for", HeaderValue::from_static("203.0.113.8"));
    let remote_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10)), 443);

    assert_eq!(
        effective_client_ip(&headers, &remote_addr),
        remote_addr.ip()
    );
}

#[test]
fn effective_client_ip_accepts_real_ip_from_trusted_loopback_proxy() {
    let mut headers = HeaderMap::new();
    headers.insert("x-real-ip", HeaderValue::from_static("198.51.100.4"));
    let remote_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 443);

    assert_eq!(
        effective_client_ip(&headers, &remote_addr),
        IpAddr::V4(Ipv4Addr::new(198, 51, 100, 4))
    );
    assert!(
        request_origin_from_headers_and_remote_addr(&headers, &remote_addr)
            .forwarded_headers_trusted
    );
}

#[test]
fn request_origin_does_not_trust_forwarded_metadata_from_public_peer() {
    let headers = HeaderMap::new();
    let remote_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10)), 443);

    assert!(
        !request_origin_from_headers_and_remote_addr(&headers, &remote_addr)
            .forwarded_headers_trusted
    );
}

#[test]
fn effective_client_ip_walks_forwarded_chain_from_trusted_proxy() {
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-forwarded-for",
        HeaderValue::from_static("203.0.113.8, 127.0.0.2"),
    );
    let remote_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 443);

    assert_eq!(
        effective_client_ip(&headers, &remote_addr),
        IpAddr::V4(Ipv4Addr::new(203, 0, 113, 8))
    );
}

#[test]
fn effective_client_ip_does_not_trust_all_trusted_forwarded_chain() {
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-forwarded-for",
        HeaderValue::from_static("127.0.0.2, 127.0.0.3"),
    );
    let remote_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 443);

    assert_eq!(
        effective_client_ip(&headers, &remote_addr),
        remote_addr.ip(),
        "a chain containing only trusted proxy addresses cannot establish the client IP"
    );
}

#[test]
fn effective_client_ip_prefers_forwarded_chain_over_conflicting_real_ip() {
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-forwarded-for",
        HeaderValue::from_static("203.0.113.8, 127.0.0.2"),
    );
    headers.insert("x-real-ip", HeaderValue::from_static("198.51.100.4"));
    let remote_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 443);

    assert_eq!(
        effective_client_ip(&headers, &remote_addr),
        IpAddr::V4(Ipv4Addr::new(203, 0, 113, 8))
    );
}

#[test]
fn effective_client_ip_rejects_ambiguous_real_ip_headers() {
    let mut headers = HeaderMap::new();
    headers.append("x-real-ip", HeaderValue::from_static("198.51.100.4"));
    headers.append("x-real-ip", HeaderValue::from_static("203.0.113.8"));
    let remote_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 443);

    assert_eq!(
        effective_client_ip(&headers, &remote_addr),
        remote_addr.ip()
    );
}

#[test]
fn decoded_request_body_bytes_decodes_zstd() {
    let payload = br#"{"model":"gpt-5.4"}"#;
    let encoded = zstd::stream::encode_all(payload.as_slice(), 0).expect("zstd body should encode");
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_ENCODING,
        HeaderValue::from_static("zstd"),
    );

    let decoded =
        decoded_request_body_bytes(&headers, encoded.as_slice()).expect("body should decode");

    assert_eq!(decoded.as_ref(), payload);
}

#[test]
fn decoded_request_body_bytes_decodes_x_gzip() {
    let payload = br#"{"model":"gpt-5.4"}"#;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(payload).expect("gzip body should write");
    let encoded = encoder.finish().expect("gzip body should finish");
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_ENCODING,
        HeaderValue::from_static("x-gzip"),
    );

    let decoded =
        decoded_request_body_bytes(&headers, encoded.as_slice()).expect("body should decode");

    assert_eq!(decoded.as_ref(), payload);
}

#[test]
fn decoded_request_body_bytes_decodes_zlib_wrapped_deflate() {
    let payload = br#"{"model":"gpt-5.4"}"#;
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(payload)
        .expect("deflate body should write");
    let encoded = encoder.finish().expect("deflate body should finish");
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_ENCODING,
        HeaderValue::from_static("deflate"),
    );

    let decoded =
        decoded_request_body_bytes(&headers, encoded.as_slice()).expect("body should decode");

    assert_eq!(decoded.as_ref(), payload);
}

#[test]
fn decoded_request_body_bytes_decodes_raw_deflate_fallback() {
    let payload = br#"{"model":"gpt-5.4"}"#;
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(payload)
        .expect("deflate body should write");
    let encoded = encoder.finish().expect("deflate body should finish");
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_ENCODING,
        HeaderValue::from_static("deflate"),
    );

    let decoded =
        decoded_request_body_bytes(&headers, encoded.as_slice()).expect("body should decode");

    assert_eq!(decoded.as_ref(), payload);
}

#[test]
fn decoded_request_body_bytes_decodes_multiple_chained_encodings() {
    let payload = br#"{"model":"gpt-5.4"}"#;
    let mut gzip_encoder = GzEncoder::new(Vec::new(), Compression::default());
    gzip_encoder
        .write_all(payload)
        .expect("gzip body should write");
    let gzipped = gzip_encoder.finish().expect("gzip body should finish");
    let encoded = zstd::stream::encode_all(gzipped.as_slice(), 0).expect("zstd body should encode");
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_ENCODING,
        HeaderValue::from_static("gzip, zstd"),
    );

    let decoded =
        decoded_request_body_bytes(&headers, encoded.as_slice()).expect("body should decode");

    assert_eq!(decoded.as_ref(), payload);
}

#[test]
fn decoded_request_body_bytes_rejects_corrupt_encoded_body() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_ENCODING,
        HeaderValue::from_static("zstd"),
    );

    let err = decoded_request_body_bytes(&headers, br#"{"model":"gpt-5.4"}"#.as_slice())
        .expect_err("corrupt body should fail");

    assert!(matches!(
        err,
        RequestBodyNormalizationError::DecodeFailed { .. }
    ));
}

#[test]
fn normalize_request_body_headers_and_bytes_clears_encoding_headers() {
    let payload = br#"{"model":"gpt-5.4"}"#;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(payload).expect("gzip body should write");
    let encoded = encoder.finish().expect("gzip body should finish");
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_ENCODING,
        HeaderValue::from_static("x-gzip"),
    );
    headers.insert(
        http::header::CONTENT_LENGTH,
        HeaderValue::from_static("999"),
    );

    let decoded =
        normalize_request_body_headers_and_bytes(&mut headers, axum::body::Bytes::from(encoded))
            .expect("body should normalize");

    assert_eq!(decoded.as_ref(), payload);
    assert!(!headers.contains_key(http::header::CONTENT_ENCODING));
    assert!(!headers.contains_key(http::header::CONTENT_LENGTH));
}

#[test]
fn decoded_request_body_bytes_rejects_unsupported_encoding() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_ENCODING,
        HeaderValue::from_static("br"),
    );

    let err = decoded_request_body_bytes(&headers, br#"{"model":"gpt-5.4"}"#.as_slice())
        .expect_err("unsupported encoding should fail");

    assert_eq!(
        err,
        RequestBodyNormalizationError::UnsupportedContentEncoding("br".to_string())
    );
}

#[test]
fn explicit_limit_rejects_oversized_uncompressed_body() {
    let limit = 4;
    let oversized = vec![b'a'; limit as usize + 1];
    let headers = HeaderMap::new();

    let err = super::decoded_request_body_bytes_with_limit(&headers, oversized.as_slice(), limit)
        .expect_err("oversized uncompressed body should fail");

    assert_eq!(
        err,
        RequestBodyNormalizationError::RequestBodyTooLarge { limit_bytes: limit }
    );
}

#[test]
fn explicit_limit_rejects_oversized_declared_length() {
    let limit = 4;
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_LENGTH,
        HeaderValue::from_str(&(limit + 1).to_string()).expect("length header should build"),
    );

    let err = super::check_request_content_length_with_limit(&headers, limit)
        .expect_err("oversized declared length should fail");

    assert_eq!(
        err,
        RequestBodyNormalizationError::RequestBodyTooLarge { limit_bytes: limit }
    );
}

#[test]
fn request_body_framing_rejects_duplicate_content_length() {
    let mut headers = HeaderMap::new();
    headers.append(http::header::CONTENT_LENGTH, HeaderValue::from_static("4"));
    headers.append(http::header::CONTENT_LENGTH, HeaderValue::from_static("4"));

    let err = super::check_request_content_length_with_limit(&headers, 10)
        .expect_err("duplicate Content-Length fields must be rejected");
    assert_eq!(err, RequestBodyNormalizationError::AmbiguousBodyFraming);
}

#[test]
fn request_body_framing_rejects_content_length_and_transfer_encoding() {
    let mut headers = HeaderMap::new();
    headers.insert(http::header::CONTENT_LENGTH, HeaderValue::from_static("4"));
    headers.insert(
        http::header::TRANSFER_ENCODING,
        HeaderValue::from_static("chunked"),
    );

    let err = super::decoded_request_body_bytes_with_limit(&headers, b"body", 10)
        .expect_err("Content-Length and Transfer-Encoding must not be combined");
    assert_eq!(err, RequestBodyNormalizationError::AmbiguousBodyFraming);
}

#[test]
fn request_body_framing_rejects_duplicate_content_encoding_fields() {
    let mut headers = HeaderMap::new();
    headers.append(
        http::header::CONTENT_ENCODING,
        HeaderValue::from_static("gzip"),
    );
    headers.append(
        http::header::CONTENT_ENCODING,
        HeaderValue::from_static("identity"),
    );

    let err = super::decoded_request_body_bytes_with_limit(&headers, b"body", 10)
        .expect_err("duplicate Content-Encoding fields must be rejected");
    assert_eq!(err, RequestBodyNormalizationError::AmbiguousBodyFraming);
}

#[test]
fn body_limits_use_safe_default_and_finite_unlimited_override() {
    let default = 64 * 1024 * 1024;
    assert_eq!(super::body_limit_bytes(None, default), default);
    assert_eq!(super::body_limit_bytes(Some("invalid"), default), default);
    assert_eq!(
        super::body_limit_bytes(Some("0"), default),
        super::MAX_CONFIGURED_BUFFERED_BODY_BYTES
    );
    assert_eq!(
        super::body_limit_bytes(Some("999999999999"), default),
        super::MAX_CONFIGURED_BUFFERED_BODY_BYTES
    );
}

#[test]
fn positive_body_limit_is_converted_from_mibibytes() {
    assert_eq!(
        super::body_limit_bytes(Some(" 8 "), 64 * 1024 * 1024),
        8 * 1024 * 1024
    );
}

#[test]
fn finite_unlimited_limit_rejects_values_above_safety_ceiling() {
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_LENGTH,
        HeaderValue::from_static("268435457"),
    );
    super::check_request_content_length_with_limit(
        &headers,
        super::MAX_CONFIGURED_BUFFERED_BODY_BYTES,
    )
    .expect_err("body above the finite safety ceiling should be rejected");

    let body = b"body remains bounded by the finite safety ceiling";
    let decoded = super::decoded_request_body_bytes_with_limit(
        &HeaderMap::new(),
        body,
        super::MAX_CONFIGURED_BUFFERED_BODY_BYTES,
    )
    .expect("body within the finite safety ceiling should pass");
    assert_eq!(decoded.as_ref(), body);
}

#[test]
fn request_body_normalization_error_maps_http_status() {
    assert_eq!(
        RequestBodyNormalizationError::BodyBufferOverloaded {
            requested_bytes: 2,
            budget_bytes: 1,
        }
        .http_status(),
        http::StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        RequestBodyNormalizationError::RequestBodyTooLarge { limit_bytes: 1 }.http_status(),
        http::StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        RequestBodyNormalizationError::DecompressedBodyTooLarge {
            encoding: "zstd".to_string(),
            limit_bytes: 1,
        }
        .http_status(),
        http::StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        RequestBodyNormalizationError::UnsupportedContentEncoding("br".to_string()).http_status(),
        http::StatusCode::BAD_REQUEST
    );
    assert_eq!(
        RequestBodyNormalizationError::DecodeFailed {
            encoding: "gzip".to_string(),
            reason: "bad".to_string(),
        }
        .http_status(),
        http::StatusCode::BAD_REQUEST
    );
}

#[test]
fn budgeted_normalization_accounts_for_encoded_input_and_output_capacity() {
    let payload = vec![b'a'; 150_000];
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&payload).expect("gzip payload");
    let encoded = encoder.finish().expect("gzip finish");
    let encoded_len = encoded.len();
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_ENCODING,
        HeaderValue::from_static("gzip"),
    );
    let mut reservations = Vec::new();

    let decoded = super::normalize_request_body_headers_and_bytes_with_budget(
        &mut headers,
        encoded.into(),
        256 * 1024,
        &mut |bytes| {
            reservations.push(bytes);
            Ok(())
        },
    )
    .expect("budgeted gzip should decode");

    assert_eq!(decoded.as_ref(), payload.as_slice());
    assert!(!headers.contains_key(http::header::CONTENT_ENCODING));
    assert_eq!(reservations[0], encoded_len + 8 * 1024);
    assert!(reservations.windows(2).all(|pair| pair[0] <= pair[1]));
    assert!(reservations.last().copied().unwrap() >= encoded_len + payload.len());
    assert!(reservations.last().copied().unwrap() <= encoded_len + payload.len() * 2);
    assert!(
        reservations.len() <= 8,
        "output growth should remain geometric"
    );
}

#[test]
fn budgeted_normalization_accounts_for_retained_encoding_layers() {
    let payload = b"small chained request body";
    let mut inner = GzEncoder::new(Vec::new(), Compression::default());
    inner.write_all(payload).expect("inner gzip payload");
    let inner = inner.finish().expect("inner gzip finish");
    let mut outer = GzEncoder::new(Vec::new(), Compression::default());
    outer.write_all(&inner).expect("outer gzip payload");
    let encoded = outer.finish().expect("outer gzip finish");
    let encoded_len = encoded.len();
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_ENCODING,
        HeaderValue::from_static("gzip, gzip"),
    );
    let mut reservations = Vec::new();

    let decoded = super::normalize_request_body_headers_and_bytes_with_budget(
        &mut headers,
        encoded.into(),
        256,
        &mut |bytes| {
            reservations.push(bytes);
            Ok(())
        },
    )
    .expect("chained gzip should decode");

    assert_eq!(decoded.as_ref(), payload);
    assert_eq!(
        reservations,
        vec![
            encoded_len + inner.len(),
            encoded_len + inner.len() + payload.len(),
        ]
    );
}

#[test]
fn budgeted_decoder_stops_before_collecting_when_capacity_is_exhausted() {
    let source = vec![b'a'; 150_000];
    let mut decoder = std::io::Cursor::new(source);
    let error = super::read_request_decoder_to_end_with_budget(
        "test",
        &mut decoder,
        256 * 1024,
        100,
        &mut |requested_bytes| {
            Err(RequestBodyNormalizationError::BodyBufferOverloaded {
                requested_bytes,
                budget_bytes: 100,
            })
        },
    )
    .expect_err("budget rejection must stop output growth");

    assert_eq!(decoder.position(), 8 * 1024);
    assert_eq!(
        error,
        RequestBodyNormalizationError::BodyBufferOverloaded {
            requested_bytes: 100 + 8 * 1024,
            budget_bytes: 100,
        }
    );
}

#[test]
fn budgeted_decoder_accepts_actual_output_when_geometric_growth_does_not_fit() {
    let source = vec![b'a'; 100_000];
    let mut decoder = std::io::Cursor::new(&source);
    let retained_input_bytes = 100;
    let budget_bytes = retained_input_bytes + source.len();
    let mut reserved_bytes = retained_input_bytes;
    let mut rejected_growth = false;

    let decoded = super::read_request_decoder_to_end_with_budget(
        "test",
        &mut decoder,
        256 * 1024,
        retained_input_bytes,
        &mut |requested_bytes| {
            if requested_bytes > budget_bytes {
                rejected_growth = true;
                return Err(RequestBodyNormalizationError::BodyBufferOverloaded {
                    requested_bytes,
                    budget_bytes,
                });
            }
            reserved_bytes = reserved_bytes.max(requested_bytes);
            Ok(())
        },
    )
    .expect("actual output within the budget should finish decoding");

    assert!(
        rejected_growth,
        "test must exercise oversized spare capacity"
    );
    assert_eq!(decoded, source);
    assert_eq!(reserved_bytes, budget_bytes);
    assert_eq!(decoded.capacity() + retained_input_bytes, budget_bytes);
}

#[test]
fn budgeted_deflate_preserves_capacity_and_size_rejections() {
    let payload = [b'a'; 128];
    let mut wrapped = ZlibEncoder::new(Vec::new(), Compression::default());
    wrapped.write_all(&payload).expect("zlib payload");
    let wrapped = wrapped.finish().expect("zlib finish");
    let mut raw = DeflateEncoder::new(Vec::new(), Compression::default());
    raw.write_all(&payload).expect("raw deflate payload");
    let raw = raw.finish().expect("raw deflate finish");

    for encoded in [wrapped, raw] {
        let mut headers = HeaderMap::new();
        headers.insert(
            http::header::CONTENT_ENCODING,
            HeaderValue::from_static("deflate"),
        );
        let rejection = RequestBodyNormalizationError::BodyBufferOverloaded {
            requested_bytes: 300,
            budget_bytes: 200,
        };
        let error = super::normalize_request_body_headers_and_bytes_with_budget(
            &mut headers,
            encoded.clone().into(),
            256,
            &mut |_| Err(rejection.clone()),
        )
        .expect_err("capacity rejection must remain an overload error");
        assert_eq!(error, rejection);
        assert!(headers.contains_key(http::header::CONTENT_ENCODING));

        let error = super::normalize_request_body_headers_and_bytes_with_budget(
            &mut headers,
            encoded.into(),
            64,
            &mut |_| Ok(()),
        )
        .expect_err("size rejection must remain a size error");
        assert!(matches!(
            error,
            RequestBodyNormalizationError::DecompressedBodyTooLarge {
                limit_bytes: 64,
                ..
            }
        ));
    }
}

#[test]
fn check_request_content_length_allows_missing_or_within_limit() {
    let empty = HeaderMap::new();
    assert!(super::check_request_content_length(&empty).is_ok());

    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::CONTENT_LENGTH,
        HeaderValue::from_static("1024"),
    );
    assert!(super::check_request_content_length(&headers).is_ok());
}

#[test]
fn trusted_request_origin_uses_real_ip_after_empty_forwarded_for_segments() {
    let mut headers = HeaderMap::new();
    headers.insert("x-forwarded-for", HeaderValue::from_static(" , unknown "));
    headers.insert("x-real-ip", HeaderValue::from_static("198.51.100.4"));

    assert_eq!(
        request_origin_from_trusted_headers(&headers)
            .client_ip
            .as_deref(),
        Some("198.51.100.4")
    );
}

#[test]
fn request_origin_falls_back_to_remote_addr() {
    let headers = HeaderMap::new();
    let remote_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10)), 443);

    assert_eq!(
        request_origin_from_headers_and_remote_addr(&headers, &remote_addr)
            .client_ip
            .as_deref(),
        Some("192.0.2.10")
    );
}

#[test]
fn tls_fingerprint_from_headers_collects_forwarded_tls_fields() {
    let mut headers = HeaderMap::new();
    headers.insert("x-aether-tls-ja3", HeaderValue::from_static("ja3-value"));
    headers.insert(
        "x-aether-tls-ja3-hash",
        HeaderValue::from_static("ja3-hash"),
    );
    headers.insert("x-aether-tls-ja4", HeaderValue::from_static("ja4-value"));
    headers.insert("x-aether-tls-protocol", HeaderValue::from_static("TLSv1.3"));
    headers.insert(
        "x-aether-tls-cipher",
        HeaderValue::from_static("TLS_AES_128_GCM_SHA256"),
    );
    headers.insert(
        "x-aether-tls-sni",
        HeaderValue::from_static("api.example.com"),
    );
    headers.insert("x-aether-tls-alpn", HeaderValue::from_static("h2"));
    headers.insert("x-aether-tls-source", HeaderValue::from_static("nginx"));

    assert_eq!(
        tls_fingerprint_from_headers(&headers),
        Some(json!({
            "source": "nginx",
            "ja3": "ja3-value",
            "ja3_hash": "ja3-hash",
            "ja4": "ja4-value",
            "protocol": "TLSv1.3",
            "cipher": "TLS_AES_128_GCM_SHA256",
            "sni": "api.example.com",
            "alpn": "h2"
        }))
    );
}
