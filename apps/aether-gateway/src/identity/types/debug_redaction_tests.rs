use super::{GatewayCredentialBundle, GatewayCredentialCarrier, GatewayPrimaryCredential};

#[test]
fn gateway_credential_debug_output_redacts_raw_authorization_values() {
    let bundle = GatewayCredentialBundle {
        authorization_bearer: Some("bundle-bearer-canary".to_string()),
        api_key: Some("bundle-api-key-canary".to_string()),
        cookie_header: Some("bundle-cookie-canary".to_string()),
        ..GatewayCredentialBundle::default()
    };
    let primary = GatewayPrimaryCredential::ProviderApiKey {
        raw: "primary-api-key-canary".to_string(),
        carrier: GatewayCredentialCarrier::ApiKey,
    };
    let debug = format!("{bundle:?} {primary:?}");
    assert!(debug.contains("[REDACTED]"));
    for secret in [
        "bundle-bearer-canary",
        "bundle-api-key-canary",
        "bundle-cookie-canary",
        "primary-api-key-canary",
    ] {
        assert!(!debug.contains(secret), "debug output leaked {secret}");
    }
}
