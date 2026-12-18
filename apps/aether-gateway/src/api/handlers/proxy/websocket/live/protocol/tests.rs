use serde_json::json;

use super::*;

#[test]
fn direct_query_requires_one_bounded_model() {
    assert_eq!(
        direct_model_from_query(Some("model=gpt-live%2Ffuture")).unwrap(),
        "gpt-live/future"
    );
    assert_eq!(
        direct_model_from_query(Some("foo=bar&model=gpt-live&trace=1")).unwrap(),
        "gpt-live"
    );
    assert_eq!(
        direct_model_from_query(Some("model=a&MODEL=b")),
        Err(LiveProtocolError::InvalidModelQuery)
    );
    assert_eq!(
        direct_model_from_query(Some("model=a&token=secret")),
        Err(LiveProtocolError::InvalidModelQuery)
    );
}

#[test]
fn direct_realtime_query_requires_quicksilver_and_preserves_model_validation() {
    assert_eq!(
        direct_realtime_model_from_query(Some(
            "intent=quicksilver&model=gpt-realtime%2Ffuture&client=codex",
        ))
        .unwrap(),
        "gpt-realtime/future"
    );
    assert_eq!(
        direct_realtime_model_from_query(Some("INTENT=QUICKSILVER&model=gpt-live")).unwrap(),
        "gpt-live"
    );

    for query in [
        None,
        Some("model=gpt-live"),
        Some("intent=other&model=gpt-live"),
        Some("intent=quicksilver&intent=quicksilver&model=gpt-live"),
        Some("intent=quicksilver&intent=other&model=gpt-live"),
    ] {
        assert_eq!(
            direct_realtime_model_from_query(query),
            Err(LiveProtocolError::InvalidLiveIntent),
            "query should not select Codex Live: {query:?}"
        );
    }
    assert_eq!(
        direct_realtime_model_from_query(Some("intent=quicksilver&model=a&MODEL=b")),
        Err(LiveProtocolError::InvalidModelQuery)
    );
    assert_eq!(
        direct_realtime_model_from_query(Some("intent=quicksilver&model=gpt-live&token=secret")),
        Err(LiveProtocolError::InvalidModelQuery)
    );
}

#[test]
fn realtime_call_create_requires_unique_quicksilver_avas_selectors() {
    assert_eq!(
        validate_realtime_call_create_query(Some(
            "intent=quicksilver&architecture=avas&future_hint=opaque"
        )),
        Ok(())
    );
    assert_eq!(
        validate_realtime_call_create_query(Some("architecture=avas")),
        Err(LiveProtocolError::InvalidLiveIntent)
    );
    for query in [
        "intent=other&architecture=avas",
        "intent=quicksilver&intent=quicksilver&architecture=avas",
    ] {
        assert_eq!(
            validate_realtime_call_create_query(Some(query)),
            Err(LiveProtocolError::InvalidLiveIntent)
        );
    }
    for query in [
        "intent=quicksilver",
        "intent=quicksilver&architecture=other",
        "intent=quicksilver&architecture=avas&ARCHITECTURE=avas",
    ] {
        assert_eq!(
            validate_realtime_call_create_query(Some(query)),
            Err(LiveProtocolError::InvalidLiveArchitecture)
        );
    }
    assert_eq!(
        validate_realtime_call_create_query(Some(
            "intent=quicksilver&architecture=avas&access_token=secret"
        )),
        Err(LiveProtocolError::InvalidModelQuery)
    );
}

#[test]
fn direct_realtime_v2_query_omits_intent_and_rejects_sideband_selectors() {
    assert_eq!(
        direct_realtime_v2_model_from_query(Some("model=gpt-realtime%2Ffuture&client=codex"))
            .unwrap(),
        "gpt-realtime/future"
    );
    for query in [
        None,
        Some("intent=quicksilver&model=gpt-live"),
        Some("intent=other&model=gpt-live"),
        Some("model=gpt-live&call_id=rtc_1"),
        Some("model=a&MODEL=b"),
        Some("model=gpt-live&token=secret"),
    ] {
        assert!(
            direct_realtime_v2_model_from_query(query).is_err(),
            "v2 query should be rejected: {query:?}"
        );
    }
}

#[test]
fn realtime_v2_request_requires_a_codex_originator() {
    let mut codex = HeaderMap::new();
    codex.insert("originator", "codex_work_desktop".parse().unwrap());
    assert!(realtime_v2_request_is_codex(
        Some("model=gpt-realtime-1.5"),
        &codex
    ));
    codex.insert("originator", "codex_cli_rs/0.145.2".parse().unwrap());
    assert!(realtime_v2_request_is_codex(
        Some("model=gpt-realtime-1.5"),
        &codex
    ));
    for (query, originator) in [
        ("model=gpt-realtime-1.5", "openai-python"),
        (
            "intent=quicksilver&model=gpt-realtime-1.5",
            "codex_work_desktop",
        ),
        ("model=gpt-realtime-1.5&call_id=rtc_1", "codex_work_desktop"),
        ("model=gpt-realtime-1.5", ""),
    ] {
        let mut headers = HeaderMap::new();
        if !originator.is_empty() {
            headers.insert("originator", originator.parse().unwrap());
        }
        assert!(!realtime_v2_request_is_codex(Some(query), &headers));
    }
}

#[test]
fn direct_protocol_starts_with_session_update_not_response_create() {
    let opaque = r#"{"type":"session.update","session":{"future_capability":{"version":2}},"future_event_field":[1,2,3]}"#;
    validate_initial_session_update(opaque).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(opaque).unwrap()["future_event_field"],
        json!([1, 2, 3])
    );
    assert_eq!(
        validate_initial_session_update(r#"{"type":"response.create","model":"gpt"}"#),
        Err(LiveProtocolError::ExpectedSessionUpdate)
    );
    assert_eq!(
        validate_initial_session_update(r#"["session.update"]"#),
        Err(LiveProtocolError::InvalidInitialEvent)
    );
    assert_eq!(
        validate_initial_session_update("not-json"),
        Err(LiveProtocolError::InvalidInitialEvent)
    );
}

#[test]
fn direct_session_update_uses_the_bounded_session_limit() {
    let oversized = format!(
        r#"{{"type":"session.update","session":{{"future":"{}"}}}}"#,
        "x".repeat(MAX_SESSION_BYTES)
    );
    assert_eq!(
        validate_initial_session_update(oversized.as_str()),
        Err(LiveProtocolError::SessionTooLarge)
    );
}

#[test]
fn multipart_round_trip_preserves_unknown_session_fields() {
    let session = json!({
        "model": "gpt-future-live",
        "instructions": "opaque",
        "future_capability": {"enabled": true},
        "audio": {"input": {"format": "pcm16"}}
    });
    let (content_type, body) = build_live_multipart("v=0\r\no=test", &session);
    let parsed = parse_live_multipart(content_type.as_str(), body.as_slice()).unwrap();
    assert_eq!(parsed.sdp, "v=0\r\no=test");
    assert_eq!(parsed.session, session);
}

#[test]
fn multipart_rejects_duplicate_or_unknown_parts() {
    let boundary = "test-boundary";
    let duplicate = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"sdp\"\r\n\r\nv=0\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"sdp\"\r\n\r\nv=1\r\n--{boundary}--\r\n"
        );
    assert_eq!(
        parse_live_multipart(
            format!("multipart/form-data; boundary={boundary}").as_str(),
            duplicate.as_bytes(),
        ),
        Err(LiveProtocolError::DuplicateMultipartPart)
    );

    let unknown = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"sdp\"\r\n\r\nv=0\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"credentials\"\r\n\r\nsecret\r\n--{boundary}--\r\n"
        );
    assert_eq!(
        parse_live_multipart(
            format!("multipart/form-data; boundary={boundary}").as_str(),
            unknown.as_bytes(),
        ),
        Err(LiveProtocolError::UnexpectedMultipartPart)
    );
}

#[test]
fn multipart_enforces_total_sdp_and_session_limits() {
    let oversized_body = vec![b'x'; MAX_MULTIPART_BODY_BYTES + 1];
    assert_eq!(
        parse_live_multipart(
            "multipart/form-data; boundary=limit",
            oversized_body.as_slice(),
        ),
        Err(LiveProtocolError::MultipartBodyTooLarge)
    );

    let oversized_sdp = "x".repeat(MAX_SDP_BYTES + 1);
    let sdp_body = format!(
            "--limit\r\nContent-Disposition: form-data; name=\"sdp\"\r\n\r\n{oversized_sdp}\r\n--limit\r\nContent-Disposition: form-data; name=\"session\"\r\n\r\n{{}}\r\n--limit--\r\n"
        );
    assert_eq!(
        parse_live_multipart("multipart/form-data; boundary=limit", sdp_body.as_bytes()),
        Err(LiveProtocolError::SdpTooLarge)
    );

    let oversized_session = format!(r#"{{"future":"{}"}}"#, "x".repeat(MAX_SESSION_BYTES));
    let session_body = format!(
            "--limit\r\nContent-Disposition: form-data; name=\"sdp\"\r\n\r\nv=0\r\n--limit\r\nContent-Disposition: form-data; name=\"session\"\r\n\r\n{oversized_session}\r\n--limit--\r\n"
        );
    assert_eq!(
        parse_live_multipart(
            "multipart/form-data; boundary=limit",
            session_body.as_bytes(),
        ),
        Err(LiveProtocolError::SessionTooLarge)
    );
}

#[test]
fn multipart_rejects_unbounded_or_ambiguous_boundaries() {
    let valid_body =
        b"--safe\r\nContent-Disposition: form-data; name=\"sdp\"\r\n\r\nv=0\r\n--safe--\r\n";
    assert_eq!(
        parse_live_multipart("application/json", valid_body),
        Err(LiveProtocolError::UnsupportedMediaType)
    );
    assert_eq!(
        parse_live_multipart(
            format!(
                "multipart/form-data; boundary={}",
                "x".repeat(MAX_BOUNDARY_BYTES + 1)
            )
            .as_str(),
            valid_body,
        ),
        Err(LiveProtocolError::InvalidBoundary)
    );
    assert_eq!(
        parse_live_multipart(
            "multipart/form-data; boundary=safe; boundary=other",
            valid_body,
        ),
        Err(LiveProtocolError::InvalidBoundary)
    );
}

#[test]
fn extracts_only_realtime_call_ids_from_location() {
    for location in [
        "https://api.openai.com/v1/live/rtc_abc-123",
        "/v1/live/550e8400-e29b-41d4-a716-446655440000",
        "/v1/realtime/calls/rtc_current",
        "https://chatgpt.com/backend-api/codex/realtime/calls/rtc_backend",
        "/v1/realtime/calls/calls/rtc_forwarded",
    ] {
        assert!(extract_call_id_from_location(location).is_ok());
    }
    assert_eq!(
        extract_call_id_from_location("/v1/live/rtc%2Fescape"),
        Err(LiveProtocolError::InvalidCallLocation)
    );
    for location in [
        "/v1/live",
        "/v1/live/not-a-call-id",
        "/unrelated/rtc_opaque",
        "?call_id=rtc_query_only",
        "/v1/realtime/calls/rtc_valid#fragment",
    ] {
        assert_eq!(
            extract_call_id_from_location(location),
            Err(LiveProtocolError::InvalidCallLocation)
        );
    }
    for dot_segment in [".", ".."] {
        assert_eq!(
            validate_call_id(dot_segment),
            Err(LiveProtocolError::InvalidCallId)
        );
    }
}

#[test]
fn recognizes_call_create_and_sideband_route_dialects() {
    assert_eq!(
        LiveRouteDialect::from_call_create_path("/v1/live"),
        Some(LiveRouteDialect::LegacyLive)
    );
    assert_eq!(
        LiveRouteDialect::from_call_create_path("/v1/realtime/calls"),
        Some(LiveRouteDialect::Realtime)
    );
    assert_eq!(
        LiveRouteDialect::from_call_create_path("/v1/realtime"),
        None
    );
    assert_eq!(
        sideband_call_from_request("/v1/live/rtc_legacy", None),
        Ok((LiveRouteDialect::LegacyLive, "rtc_legacy".to_string()))
    );
    assert_eq!(
        sideband_call_from_request(
            "/v1/realtime",
            Some("intent=quicksilver&call_id=rtc_current")
        ),
        Ok((LiveRouteDialect::Realtime, "rtc_current".to_string()))
    );
}

#[test]
fn realtime_sideband_query_rejects_ambiguous_or_sensitive_call_ids() {
    assert!(realtime_sideband_query_has_call_id(Some("call_id=")));
    assert!(realtime_sideband_query_has_call_id(Some(
        "CALL_ID=rtc_one&call_id=rtc_two"
    )));
    for query in [
        "call_id=",
        "call_id=rtc_one&call_id=rtc_two",
        "call_id=rtc_valid&token=secret",
        "model=gpt-realtime",
    ] {
        assert_eq!(
            sideband_call_from_request("/v1/realtime", Some(query)),
            Err(LiveProtocolError::InvalidCallId)
        );
    }
}

#[test]
fn opaque_event_discriminator_does_not_project_unknown_fields() {
    let raw = r#"{"type":"delegation.created","unknown":{"nested":[1,2,3]}}"#;
    assert_eq!(event_type(raw).as_deref(), Some("delegation.created"));
    assert_eq!(
        serde_json::from_str::<Value>(raw).unwrap()["unknown"]["nested"][2],
        3
    );
}
