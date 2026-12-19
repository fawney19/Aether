use super::{
    apply_notification_item_template, important_notification_configured, parse_channel_filter,
    parse_notification_items, parse_recipient_list, ImportantNotification,
    ImportantNotificationChannelFilter, IMPORTANT_NOTIFICATION_EMAIL_ENABLED_KEY,
    IMPORTANT_NOTIFICATION_EMAIL_RECIPIENTS_KEY, MAX_NOTIFICATION_ITEMS,
    MAX_NOTIFICATION_RECIPIENTS, MAX_NOTIFICATION_RECIPIENT_BYTES, MAX_NOTIFICATION_TEMPLATE_BYTES,
};
use crate::{data::GatewayDataState, AppState};
use aether_crypto::DEVELOPMENT_ENCRYPTION_KEY;
use serde_json::json;

#[test]
fn notification_test_rejects_invalid_channels_instead_of_using_defaults() {
    use super::ImportantNotificationTestRequest as Request;

    for input in [
        r#"{"channel":"mailer"}"#,
        r#"{"channel":""}"#,
        r#"{"channel":null}"#,
        r#"{"channel":true}"#,
        r#"{"channeel":"bark"}"#,
        r#"{"channel":"bark","channel":"all"}"#,
        r#"{"channel":"bark","item_key":3}"#,
        "[]",
        "null",
        "{",
    ] {
        assert!(Request::parse(Some(input.as_bytes())).is_err(), "{input}");
    }
    for input in [None, Some(""), Some("{}"), Some(r#"{"channel":"global"}"#)] {
        let request = Request::parse(input.map(str::as_bytes)).unwrap();
        assert_eq!(request.channel, None);
    }
    for (raw, expected) in [
        ("email", ImportantNotificationChannelFilter::Email),
        (" ALL ", ImportantNotificationChannelFilter::All),
        (
            "server_chan",
            ImportantNotificationChannelFilter::ServerChan,
        ),
        ("serverchan", ImportantNotificationChannelFilter::ServerChan),
        ("serve_chan", ImportantNotificationChannelFilter::ServerChan),
        ("bark", ImportantNotificationChannelFilter::Bark),
    ] {
        let input = json!({"channel": raw, "item_key": "provider_quota_alert"}).to_string();
        let request = Request::parse(Some(input.as_bytes())).unwrap();
        assert_eq!(request.channel, Some(expected));
        assert_eq!(request.item_key.as_deref(), Some("provider_quota_alert"));
    }
}

#[tokio::test]
async fn unused_email_channel_does_not_load_or_migrate_smtp_password() {
    for (email_enabled, recipients) in [(false, "ops@example.com"), (true, "")] {
        let data = GatewayDataState::disabled()
            .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY)
            .with_system_config_values_for_tests(vec![
                (
                    IMPORTANT_NOTIFICATION_EMAIL_ENABLED_KEY.to_string(),
                    json!(email_enabled),
                ),
                (
                    IMPORTANT_NOTIFICATION_EMAIL_RECIPIENTS_KEY.to_string(),
                    json!(recipients),
                ),
                ("smtp_host".to_string(), json!("smtp.example.com")),
                ("smtp_user".to_string(), json!("ops@example.com")),
                ("smtp_password".to_string(), json!("unused-smtp-password")),
                ("smtp_from_email".to_string(), json!("ops@example.com")),
            ]);
        let state = AppState::new()
            .expect("gateway state should build")
            .with_data_state_for_tests(data);
        assert!(!important_notification_configured(&state).await.unwrap());
        assert_eq!(
            state
                .read_system_config_json_value_strong("smtp_password")
                .await
                .unwrap(),
            Some(json!("unused-smtp-password"))
        );
    }
}

#[test]
fn parse_recipient_list_accepts_arrays_and_delimiters() {
    assert_eq!(
        parse_recipient_list(Some(&json!([
            "ops@example.com, admin@example.com",
            "ops@example.com"
        ]))),
        vec![
            "admin@example.com".to_string(),
            "ops@example.com".to_string()
        ]
    );
}

#[test]
fn parse_recipient_list_bounds_fanout_and_drops_oversized_entries() {
    let oversized = "x".repeat(MAX_NOTIFICATION_RECIPIENT_BYTES + 1);
    let many = (0..(MAX_NOTIFICATION_RECIPIENTS + 20))
        .map(|index| format!("user{index}@example.com"))
        .collect::<Vec<_>>()
        .join(",");
    let recipients = parse_recipient_list(Some(&json!([oversized.clone(), many])));
    assert!(recipients.len() <= MAX_NOTIFICATION_RECIPIENTS);
    assert!(!recipients.iter().any(|value| value == &oversized));
}

#[test]
fn parse_notification_items_reads_channel_and_user_email_flag() {
    let items = parse_notification_items(Some(&json!([
        {
            "key": "user_balance_low",
            "name": "用户余额不足",
            "enabled": true,
            "channel": "email",
            "title_template": "余额提醒",
            "markdown_template": "{user_email}: {balance}",
            "user_email_enabled": true
        }
    ])));

    assert_eq!(items.len(), 1);
    assert_eq!(items[0].key, "user_balance_low");
    assert_eq!(
        items[0].channel,
        Some(ImportantNotificationChannelFilter::Email)
    );
    assert!(items[0].user_email_enabled);
}

#[test]
fn parse_notification_items_bounds_templates_and_count() {
    let oversized = "x".repeat(MAX_NOTIFICATION_TEMPLATE_BYTES + 1);
    let raw = (0..(MAX_NOTIFICATION_ITEMS + 10))
        .map(|index| {
            json!({
                "key": format!("item_{index}"),
                "title_template": oversized.clone(),
            })
        })
        .collect::<Vec<_>>();
    let items = parse_notification_items(Some(&json!(raw)));
    assert!(items.len() <= MAX_NOTIFICATION_ITEMS);
    assert!(items.iter().all(|item| item.title_template.is_none()));
}

#[test]
fn parse_channel_filter_accepts_bark() {
    assert_eq!(
        parse_channel_filter("bark"),
        Some(ImportantNotificationChannelFilter::Bark)
    );
}

#[test]
fn item_template_renders_fallback_and_variables() {
    let items = parse_notification_items(Some(&json!([
        {
            "key": "provider_quota_alert",
            "name": "号池额度不足",
            "title_template": "额度提醒：{provider_name}",
            "markdown_template": "{body}\n剩余：{total_available}",
            "text_template": "{text_body}\n剩余：{total_available}"
        }
    ])));
    let rendered = apply_notification_item_template(
        Some(&items[0]),
        ImportantNotification {
            title: "默认标题".to_string(),
            markdown_body: "默认正文".to_string(),
            text_body: "默认文本".to_string(),
        },
        &[
            ("provider_name", "示例 Provider".to_string()),
            ("total_available", "8.0000".to_string()),
        ],
    );

    assert_eq!(rendered.title, "额度提醒：示例 Provider");
    assert_eq!(rendered.markdown_body, "默认正文\n剩余：8.0000");
    assert_eq!(rendered.text_body, "默认文本\n剩余：8.0000");
}
