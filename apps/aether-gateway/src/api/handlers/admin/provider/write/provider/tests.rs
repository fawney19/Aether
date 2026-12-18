use super::{normalize_provider_request_timeout, normalize_provider_stream_first_byte_timeout};

#[test]
fn provider_request_timeout_accepts_the_execution_protocol_range() {
    assert_eq!(normalize_provider_request_timeout(Some(1.0)), Ok(Some(1.0)));
    assert_eq!(
        normalize_provider_request_timeout(Some(
            aether_contracts::MAX_EXECUTION_REQUEST_TIMEOUT_SECS as f64,
        )),
        Ok(Some(
            aether_contracts::MAX_EXECUTION_REQUEST_TIMEOUT_SECS as f64,
        ))
    );
    assert!(normalize_provider_request_timeout(Some(0.0)).is_err());
    assert!(normalize_provider_request_timeout(Some(
        aether_contracts::MAX_EXECUTION_REQUEST_TIMEOUT_SECS as f64 + 1.0,
    ))
    .is_err());
    assert!(normalize_provider_request_timeout(Some(f64::NAN)).is_err());
}

#[test]
fn provider_stream_first_byte_timeout_keeps_its_protocol_range() {
    assert_eq!(
        normalize_provider_stream_first_byte_timeout(Some(1.0)),
        Ok(Some(1.0))
    );
    assert_eq!(
        normalize_provider_stream_first_byte_timeout(Some(
            aether_contracts::MAX_EXECUTION_STREAM_FIRST_BYTE_TIMEOUT_SECS as f64,
        )),
        Ok(Some(
            aether_contracts::MAX_EXECUTION_STREAM_FIRST_BYTE_TIMEOUT_SECS as f64,
        ))
    );
    assert!(normalize_provider_stream_first_byte_timeout(Some(
        aether_contracts::MAX_EXECUTION_STREAM_FIRST_BYTE_TIMEOUT_SECS as f64 + 1.0,
    ))
    .is_err());
}
