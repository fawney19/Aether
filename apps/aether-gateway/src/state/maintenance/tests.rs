use super::admin_usage_aggregate_import_error;

#[test]
fn usage_aggregate_import_invalid_input_is_projected_to_a_safe_client_message() {
    let error = admin_usage_aggregate_import_error(
        "postgres table stats_user_daily row secret-user contains column password".to_string(),
    );

    match error {
        super::GatewayError::Client { status, message } => {
            assert_eq!(status, http::StatusCode::BAD_REQUEST);
            assert_eq!(message, "usage aggregate import payload is invalid");
            assert!(!message.contains("secret-user"));
            assert!(!message.contains("password"));
        }
        other => panic!("expected client-safe import error, got {other:?}"),
    }
}
