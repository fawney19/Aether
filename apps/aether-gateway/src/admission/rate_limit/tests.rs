use super::{FrontdoorUserRpmConfig, FrontdoorUserRpmLimiter, FrontdoorUserRpmOutcome};
use crate::api::control::GatewayControlDecision;
use crate::identity::GatewayControlAuthContext;
use crate::AppState;

fn sample_decision(auth_context: GatewayControlAuthContext) -> GatewayControlDecision {
    GatewayControlDecision {
        public_path: "/v1/chat/completions".to_string(),
        public_query_string: None,
        route_class: Some("ai_public".to_string()),
        route_family: Some("openai".to_string()),
        route_kind: Some("chat".to_string()),
        client_surface: None,
        api_operation: None,
        gateway_credential_carrier: None,
        request_auth_channel: None,
        auth_endpoint_signature: Some("openai:chat".to_string()),
        execution_runtime_candidate: true,
        auth_context: Some(auth_context),
        admin_principal: None,
        local_auth_rejection: None,
        model_directive_policy: Default::default(),
    }
}

#[tokio::test]
async fn limiter_uses_memory_fallback_for_explicit_user_rate_limit() {
    let limiter = FrontdoorUserRpmLimiter::new(FrontdoorUserRpmConfig::new(60, 120, false));
    let decision = sample_decision(GatewayControlAuthContext {
        user_id: "user-1".to_string(),
        api_key_id: "key-1".to_string(),
        username: None,
        api_key_name: None,
        balance_remaining: Some(10.0),
        access_allowed: true,
        user_rate_limit: Some(1),
        api_key_rate_limit: Some(10),
        api_key_is_standalone: false,
        admin_bypass_limits: false,
        local_rejection: None,
        allowed_models: None,
        ip_rules: None,
        verified_api_key_hash: None,
    });
    let state = AppState::new().expect("state should build for tests");

    let first = limiter
        .check_and_consume(&state, Some(&decision))
        .await
        .expect("check should succeed");
    assert_eq!(first, FrontdoorUserRpmOutcome::Allowed);

    let second = limiter
        .check_and_consume(&state, Some(&decision))
        .await
        .expect("check should succeed");
    match second {
        FrontdoorUserRpmOutcome::Rejected(rejection) => {
            assert_eq!(rejection.scope, "user");
            assert_eq!(rejection.limit, 1);
        }
        other => panic!("expected rejection, got {other:?}"),
    }
}

#[tokio::test]
async fn limiter_uses_system_default_for_missing_user_rate_limit() {
    let limiter = FrontdoorUserRpmLimiter::new(FrontdoorUserRpmConfig::new(60, 120, false))
        .with_system_default_limit_for_tests(1);
    let decision = sample_decision(GatewayControlAuthContext {
        user_id: "user-1".to_string(),
        api_key_id: "key-1".to_string(),
        username: None,
        api_key_name: None,
        balance_remaining: Some(10.0),
        access_allowed: true,
        user_rate_limit: None,
        api_key_rate_limit: Some(10),
        api_key_is_standalone: false,
        admin_bypass_limits: false,
        local_rejection: None,
        allowed_models: None,
        ip_rules: None,
        verified_api_key_hash: None,
    });
    let state = AppState::new().expect("state should build for tests");

    let first = limiter
        .check_and_consume(&state, Some(&decision))
        .await
        .expect("check should succeed");
    assert_eq!(first, FrontdoorUserRpmOutcome::Allowed);

    let second = limiter
        .check_and_consume(&state, Some(&decision))
        .await
        .expect("check should succeed");
    match second {
        FrontdoorUserRpmOutcome::Rejected(rejection) => {
            assert_eq!(rejection.scope, "user");
            assert_eq!(rejection.limit, 1);
        }
        other => panic!("expected rejection, got {other:?}"),
    }
}

#[tokio::test]
async fn limiter_skips_admin_bypass_context() {
    let limiter = FrontdoorUserRpmLimiter::new(FrontdoorUserRpmConfig::new(60, 120, false))
        .with_system_default_limit_for_tests(1);
    let decision = sample_decision(GatewayControlAuthContext {
        user_id: "admin-1".to_string(),
        api_key_id: "key-1".to_string(),
        username: None,
        api_key_name: None,
        balance_remaining: Some(10.0),
        access_allowed: true,
        user_rate_limit: Some(1),
        api_key_rate_limit: Some(1),
        api_key_is_standalone: false,
        admin_bypass_limits: true,
        local_rejection: None,
        allowed_models: None,
        ip_rules: None,
        verified_api_key_hash: None,
    });
    let state = AppState::new().expect("state should build for tests");

    let first = limiter
        .check_and_consume(&state, Some(&decision))
        .await
        .expect("check should succeed");
    let second = limiter
        .check_and_consume(&state, Some(&decision))
        .await
        .expect("check should succeed");

    assert_eq!(first, FrontdoorUserRpmOutcome::NotApplicable);
    assert_eq!(second, FrontdoorUserRpmOutcome::NotApplicable);
}

#[test]
fn config_normalizes_non_positive_values() {
    let config = FrontdoorUserRpmConfig::new(0, 0, true);
    assert_eq!(config.bucket_seconds(), 1);
    assert_eq!(config.key_ttl_seconds(), 1);
    // `new(..., true)` remains the explicit opt-in path.
    assert!(config.fail_open());
    assert!(config.allow_local_fallback());
}

#[test]
fn default_config_fails_closed_while_explicit_opt_in_remains_available() {
    assert!(!FrontdoorUserRpmConfig::default().fail_open());
    assert!(FrontdoorUserRpmConfig::new(60, 120, true).fail_open());
}

#[tokio::test]
async fn limiter_uses_runtime_state_when_local_fallback_disabled() {
    let limiter = FrontdoorUserRpmLimiter::new(
        FrontdoorUserRpmConfig::new(60, 120, false).with_local_fallback(false),
    );
    let decision = sample_decision(GatewayControlAuthContext {
        user_id: "user-1".to_string(),
        api_key_id: "key-1".to_string(),
        username: None,
        api_key_name: None,
        balance_remaining: Some(10.0),
        access_allowed: true,
        user_rate_limit: Some(1),
        api_key_rate_limit: Some(10),
        api_key_is_standalone: false,
        admin_bypass_limits: false,
        local_rejection: None,
        allowed_models: None,
        ip_rules: None,
        verified_api_key_hash: None,
    });
    let state = AppState::new().expect("state should build for tests");

    let first = limiter
        .check_and_consume(&state, Some(&decision))
        .await
        .expect("runtime check should succeed");
    assert_eq!(first, FrontdoorUserRpmOutcome::Allowed);

    let second = limiter
        .check_and_consume(&state, Some(&decision))
        .await
        .expect("runtime check should succeed");
    match second {
        FrontdoorUserRpmOutcome::Rejected(rejection) => {
            assert_eq!(rejection.scope, "user");
            assert_eq!(rejection.limit, 1);
        }
        other => panic!("expected rejection, got {other:?}"),
    }
}
