use super::{referral_data_error, REFERRAL_INVALID_INPUT_FALLBACK};

#[test]
fn referral_invalid_input_projection_allowlists_domain_messages() {
    let known = super::referral_data_error(aether_data_runtime::DataLayerError::InvalidInput(
        "邀请码无效".to_string(),
    ));
    match known {
        crate::GatewayError::Client { message, .. } => assert_eq!(message, "邀请码无效"),
        other => panic!("expected client error, got {other:?}"),
    }

    let secret = "database table referral_rewards row reward-secret has invalid wallet";
    let unknown = referral_data_error(aether_data_runtime::DataLayerError::InvalidInput(
        secret.to_string(),
    ));
    match unknown {
        crate::GatewayError::Client { message, .. } => {
            assert_eq!(message, REFERRAL_INVALID_INPUT_FALLBACK);
            assert!(!message.contains("reward-secret"));
            assert!(!message.contains("referral_rewards"));
        }
        other => panic!("expected client error, got {other:?}"),
    }
}

#[test]
fn referral_void_race_is_a_safe_conflict() {
    let error = referral_data_error(aether_data_runtime::DataLayerError::InvalidInput(
        "返利状态已变化，请刷新后重试".to_string(),
    ));
    match error {
        crate::GatewayError::Client { status, message } => {
            assert_eq!(status, axum::http::StatusCode::CONFLICT);
            assert_eq!(message, "返利状态已变化，请刷新后重试");
        }
        other => panic!("expected client error, got {other:?}"),
    }
}
