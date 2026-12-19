use super::*;

#[test]
fn device_id_is_bounded_and_header_takes_precedence() {
    let query = Some("other=1&client_device_id=phone%2D1");
    let mut headers = HeaderMap::new();
    assert_eq!(
        client_device_id(&headers, query).as_deref(),
        Some("phone-1")
    );
    assert_eq!(client_device_id(&headers, None), None);
    headers.insert("x-client-device-id", "browser_1".parse().unwrap());
    assert_eq!(
        client_device_id(&headers, query).as_deref(),
        Some("browser_1")
    );
    headers.insert("x-client-device-id", "bad.id".parse().unwrap());
    assert_eq!(client_device_id(&headers, query), None);
    for length in [128, 129] {
        headers.insert("x-client-device-id", "a".repeat(length).parse().unwrap());
        assert_eq!(client_device_id(&headers, None).is_some(), length == 128);
    }
}

#[test]
fn every_console_session_checks_expiry_revocation_version_and_device() {
    let now = Utc::now();
    let mut session = GatewayUserSessionView::new(
        "session".into(),
        "owner".into(),
        "desktop".into(),
        None,
        "hash".into(),
        None,
        None,
        None,
        Some(now + chrono::Duration::minutes(1)),
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .unwrap();
    assert!(check_binding(&session, 0, "desktop", now).is_ok());
    assert!(matches!(
        check_binding(&session, 1, "desktop", now),
        Err(SessionError::InvalidSession)
    ));
    assert!(matches!(
        check_binding(&session, 0, "phone", now),
        Err(SessionError::DeviceMismatch)
    ));
    assert!(matches!(
        check_binding(&session, 0, "desktop", now + chrono::Duration::minutes(2)),
        Err(SessionError::InvalidSession)
    ));
    session.revoked_at = Some(now);
    assert!(matches!(
        check_binding(&session, 0, "desktop", now),
        Err(SessionError::InvalidSession)
    ));
}
