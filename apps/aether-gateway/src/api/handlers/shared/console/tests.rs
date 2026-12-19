use super::*;

#[test]
fn fills_only_missing_error_fields_and_preserves_validation_details() {
    let cases = [
        (
            json!({"detail":"bad input"}),
            "bad input",
            "invalid_request",
        ),
        (
            json!({"detail":{"message":"retry later","reason":"conflict"}}),
            "retry later",
            "invalid_request",
        ),
        (
            json!({"detail":[{"loc":["body","name"],"msg":"required"}]}),
            "Bad Request",
            "invalid_request",
        ),
        (
            json!({"message":"required","field":"name"}),
            "required",
            "invalid_request",
        ),
        (
            json!({"error":{"message":"denied","type":"custom","details":{"field":"name"}}}),
            "denied",
            "custom",
        ),
    ];
    for (mut payload, expected, kind) in cases {
        let original = payload.clone();
        assert!(complete_error(StatusCode::BAD_REQUEST, &mut payload));
        assert_eq!(payload["error"]["message"], expected);
        assert_eq!(payload["error"]["type"], kind);
        for (key, value) in original.as_object().unwrap() {
            assert_eq!(&payload[key], value);
        }
        assert!(payload.get("detail").is_some());
        assert!(!complete_error(StatusCode::BAD_REQUEST, &mut payload));
    }
}

#[tokio::test]
async fn preserves_transport_headers_and_removes_obsolete_entity_headers() {
    let response = Response::builder()
        .status(StatusCode::TOO_MANY_REQUESTS)
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::CONTENT_LENGTH, "18")
        .header(header::ETAG, "\"old\"")
        .header(header::SET_COOKIE, "session=; Max-Age=0")
        .header(header::SET_COOKIE, "extra=; Max-Age=0")
        .header(header::RETRY_AFTER, "30")
        .body(Body::from(r#"{"detail":"limit"}"#))
        .unwrap();
    let response = normalize_error(response).await.unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .count(),
        2
    );
    assert_eq!(response.headers()[header::RETRY_AFTER], "30");
    assert!(!response.headers().contains_key(header::CONTENT_LENGTH));
    assert!(!response.headers().contains_key(header::ETAG));
    let bytes = to_bytes(response.into_body(), MAX_ERROR_BYTES)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        json!({"detail":"limit","error":{"message":"limit","type":"rate_limit_error"}})
    );
}

#[tokio::test]
async fn preserves_unrelated_responses_byte_for_byte() {
    let data = r#"{"detail":"example"}"#;
    let normal = (header::CONTENT_TYPE, "application/json");
    for (status, extra, body) in [
        (200, normal.clone(), data.to_owned()),
        (
            400,
            (header::CONTENT_DISPOSITION, "attachment"),
            data.to_owned(),
        ),
        (400, (header::CONTENT_ENCODING, "gzip"), data.to_owned()),
        (400, (header::CONTENT_TYPE, "text/plain"), data.to_owned()),
        (
            400,
            normal.clone(),
            format!("{data:>width$}", width = MAX_ERROR_BYTES + 1),
        ),
        (400, normal.clone(), "invalid json".to_owned()),
        (400, normal, r#"[ {"detail":"example"} ]"#.to_owned()),
    ] {
        let mut response = Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ETAG, "\"original\"")
            .body(Body::from(body.clone()))
            .unwrap();
        response
            .headers_mut()
            .insert(extra.0, extra.1.parse().unwrap());
        let response = normalize_error(response).await.unwrap();
        assert!(response.headers().contains_key(header::ETAG));
        assert_eq!(
            to_bytes(response.into_body(), usize::MAX).await.unwrap(),
            body
        );
    }
}

#[tokio::test]
async fn never_polls_streams_even_with_a_small_declared_length() {
    let stream = futures_util::stream::poll_fn(
        |_| -> std::task::Poll<Option<std::io::Result<axum::body::Bytes>>> {
            panic!("response stream was polled")
        },
    );
    let response = Response::builder()
        .status(StatusCode::BAD_GATEWAY)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_LENGTH, "20")
        .body(Body::from_stream(stream))
        .unwrap();
    assert!(normalize_error(response)
        .await
        .unwrap()
        .body()
        .size_hint()
        .exact()
        .is_none());
}

#[tokio::test]
async fn typed_errors_have_both_fields_without_a_second_decode() {
    let response = error_response(StatusCode::FORBIDDEN, "denied");
    assert!(response.extensions().get::<FormattedError>().is_some());
    let response = normalize_error(response).await.unwrap();
    let bytes = to_bytes(response.into_body(), MAX_ERROR_BYTES)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        json!({"detail":"denied","error":{"message":"denied","type":"permission_denied"}})
    );
}
