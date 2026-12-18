use super::admin_usage_body_load_error_code;
use crate::GatewayError;

#[tokio::test]
async fn admin_usage_raw_body_does_not_decode_or_reencode_stored_bytes() {
    use super::{admin_usage_raw_payload_response, StoredUsageBodyPayload};
    for (payload, encoding, expected) in [
        (
            StoredUsageBodyPayload::Gzip(vec![31, 139, 8, 0, 1]),
            "gzip",
            vec![31, 139, 8, 0, 1],
        ),
        (
            StoredUsageBodyPayload::Json(b"{ \"untouched\" : true }".to_vec()),
            "json",
            b"{ \"untouched\" : true }".to_vec(),
        ),
    ] {
        let response = admin_usage_raw_payload_response(payload);
        assert_eq!(response.headers()["content-encoding"], "identity");
        assert_eq!(response.headers()["x-aether-body-encoding"], encoding);
        let bytes = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(bytes.as_ref(), expected.as_slice());
    }
}

#[test]
fn body_load_errors_expose_safe_codes_instead_of_internal_messages() {
    for (message, expected) in [
        (
            "unexpected database value: decompressed usage json exceeds 67108864 bytes",
            "too_large",
        ),
        (
            "failed to decompress usage json: invalid gzip header",
            "decode_failed",
        ),
        (
            "failed to parse decompressed usage json: invalid JSON",
            "decode_failed",
        ),
        (
            "postgres error: private connection details",
            "storage_unavailable",
        ),
    ] {
        assert_eq!(
            admin_usage_body_load_error_code(&GatewayError::Internal(message.to_string())),
            expected
        );
    }
}
