use super::admin_provider_ops_verify_execution_error_message;

#[test]
fn provider_ops_transport_errors_do_not_echo_urls_or_credentials() {
    let raw = "connection failed for https://user:password@api.example.test/path?token=secret";
    let projected = admin_provider_ops_verify_execution_error_message(raw);
    assert_eq!(projected, "连接失败");
    for secret in ["user", "password", "token", "secret", "api.example.test"] {
        assert!(!projected.contains(secret), "leaked {secret}");
    }
}
