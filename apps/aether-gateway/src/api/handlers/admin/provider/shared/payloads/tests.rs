use super::{
    AdminCodexResetCreditConsumeRequest, AdminProviderKeyCreateRequest,
    AdminProviderKeyUpdateRequest,
};

#[test]
fn provider_key_request_debug_output_redacts_authorization_material() {
    let create = serde_json::from_value::<AdminProviderKeyCreateRequest>(serde_json::json!({
        "name": "key",
        "api_key": "create-api-key-canary",
        "auth_config": {"refresh_token": "create-refresh-token-canary"},
        "fingerprint": {"device_id": "create-device-canary"}
    }))
    .expect("create request should deserialize");
    let update = serde_json::from_value::<AdminProviderKeyUpdateRequest>(serde_json::json!({
        "api_key": "update-api-key-canary",
        "auth_config": {"refresh_token": "update-refresh-token-canary"},
        "proxy": {"password": "update-proxy-canary"},
        "fingerprint": {"device_id": "update-device-canary"}
    }))
    .expect("update request should deserialize");

    let create_debug = format!("{create:?}");
    let update_debug = format!("{update:?}");
    assert!(create_debug.contains("[REDACTED]"));
    assert!(update_debug.contains("[REDACTED]"));
    for secret in [
        "create-api-key-canary",
        "create-refresh-token-canary",
        "create-device-canary",
    ] {
        assert!(
            !create_debug.contains(secret),
            "create debug leaked {secret}"
        );
    }
    for secret in [
        "update-api-key-canary",
        "update-refresh-token-canary",
        "update-proxy-canary",
        "update-device-canary",
    ] {
        assert!(
            !update_debug.contains(secret),
            "update debug leaked {secret}"
        );
    }
}

#[test]
fn codex_reset_credit_consume_requires_an_explicit_credential_generation() {
    assert!(
        serde_json::from_value::<AdminCodexResetCreditConsumeRequest>(
            serde_json::json!({"idempotency_key":"reset-old-client"}),
        )
        .is_err()
    );

    let legacy_account =
        serde_json::from_value::<AdminCodexResetCreditConsumeRequest>(serde_json::json!({
            "idempotency_key":"reset-legacy-account",
            "expected_credential_generation":null,
        }))
        .expect("explicit null should fence an account without a generation");
    assert!(legacy_account.expected_credential_generation.is_null());

    let generated_account =
        serde_json::from_value::<AdminCodexResetCreditConsumeRequest>(serde_json::json!({
            "idempotency_key":"reset-generated-account",
            "expected_credential_generation":"credential-v2",
        }))
        .expect("string generation should deserialize");
    assert_eq!(
        generated_account.expected_credential_generation,
        serde_json::json!("credential-v2")
    );
}
