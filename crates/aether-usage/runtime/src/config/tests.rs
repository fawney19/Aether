use super::UsageRuntimeConfig;

#[test]
fn disabled_config_is_valid() {
    assert!(UsageRuntimeConfig::disabled().validate().is_ok());
}

#[test]
fn enabled_config_rejects_empty_stream_key() {
    let config = UsageRuntimeConfig {
        enabled: true,
        stream_key: String::new(),
        ..UsageRuntimeConfig::default()
    };
    assert!(config.validate().is_err());
}

#[test]
fn enabled_config_rejects_dead_letter_stream_equal_to_source() {
    let mut config = UsageRuntimeConfig::default();
    config.dlq_stream_key = config.stream_key.clone();
    assert!(config.validate().is_ok());
    config.enabled = true;
    assert!(matches!(
        config.validate(),
        Err(aether_data_contracts::DataLayerError::InvalidConfiguration(message))
            if message.contains("must be different")
    ));
}

#[test]
fn enabled_config_rejects_zero_terminal_submission_limit() {
    let config = UsageRuntimeConfig {
        enabled: true,
        terminal_submission_max_in_flight: 0,
        ..UsageRuntimeConfig::default()
    };
    assert!(config.validate().is_err());
}

#[test]
fn queue_payload_limit_defaults_to_one_mib_and_rejects_zero_when_enabled() {
    let mut config = UsageRuntimeConfig::default();
    assert_eq!(config.queue_payload_max_bytes, 1024 * 1024);
    config.queue_payload_max_bytes = 0;
    assert!(config.validate().is_ok());
    config.enabled = true;
    assert!(matches!(
        config.validate(),
        Err(aether_data_contracts::DataLayerError::InvalidConfiguration(message))
            if message.contains("queue_payload_max_bytes")
    ));
    config.queue_payload_max_bytes = 1;
    assert!(config.validate().is_ok());
}
