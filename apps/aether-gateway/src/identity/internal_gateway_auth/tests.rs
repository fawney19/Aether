use super::*;

#[test]
fn secret_configuration_fails_closed_and_debug_never_contains_secret() {
    assert_eq!(
        InternalGatewayAuthConfig::from_secret_value(None).status(),
        "disabled"
    );
    assert_eq!(
        InternalGatewayAuthConfig::from_secret_value(Some("short")).status(),
        "misconfigured"
    );
    let secret = "internal-gateway-test-secret-32-bytes-minimum";
    let config = InternalGatewayAuthConfig::from_secret_value(Some(secret));
    assert_eq!(config.status(), "hmac_authenticated");
    assert!(!format!("{config:?}").contains(secret));
}
