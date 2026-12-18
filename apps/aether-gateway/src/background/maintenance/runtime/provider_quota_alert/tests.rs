use super::{
    provider_quota_alert_should_notify, ProviderQuotaAlertRuntimeState,
    PROVIDER_QUOTA_ALERT_REPEAT_COOLDOWN_SECS,
};

#[test]
fn quota_alert_notifies_on_first_drop_and_after_cooldown() {
    assert!(provider_quota_alert_should_notify(100, 3.0, 5.0, None));
    assert!(provider_quota_alert_should_notify(
        100,
        3.0,
        5.0,
        Some(&ProviderQuotaAlertRuntimeState {
            below_threshold: false,
            ..ProviderQuotaAlertRuntimeState::default()
        })
    ));
    assert!(!provider_quota_alert_should_notify(
        100,
        3.0,
        5.0,
        Some(&ProviderQuotaAlertRuntimeState {
            below_threshold: true,
            last_notified_at: Some(90),
            ..ProviderQuotaAlertRuntimeState::default()
        })
    ));
    assert!(provider_quota_alert_should_notify(
        100 + PROVIDER_QUOTA_ALERT_REPEAT_COOLDOWN_SECS,
        3.0,
        5.0,
        Some(&ProviderQuotaAlertRuntimeState {
            below_threshold: true,
            last_notified_at: Some(100),
            ..ProviderQuotaAlertRuntimeState::default()
        })
    ));
}

#[test]
fn quota_alert_does_not_notify_above_threshold() {
    assert!(!provider_quota_alert_should_notify(100, 6.0, 5.0, None));
}
