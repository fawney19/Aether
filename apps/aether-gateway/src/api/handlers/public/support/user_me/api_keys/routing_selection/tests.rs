use std::sync::Arc;

use aether_data_contracts::repository::routing_profiles::StoredRoutingGroup;
use aether_data_runtime::repository::routing_profiles::InMemoryRoutingGroupRepository;
use serde_json::json;

use super::*;

fn group(id: &str, enabled: bool, visible: Value) -> StoredRoutingGroup {
    StoredRoutingGroup {
        id: id.to_string(),
        name: format!("{id} current name"),
        description: None,
        enabled,
        is_system_default: false,
        sort_order: 0,
        config_json: json!({"user_visible": visible}),
        version: 1,
        created_at: 1,
        updated_at: 1,
        published_at: None,
    }
}

fn state() -> AppState {
    let repository = Arc::new(InMemoryRoutingGroupRepository::seed(
        [
            group("public", true, json!(true)),
            group("hidden", true, json!(false)),
            group("disabled", false, json!(true)),
            group("legacy", true, Value::Null),
            group("malformed", true, json!("true")),
        ],
        [],
        [],
    ));
    AppState::new().unwrap().with_data_state_for_tests(
        crate::data::GatewayDataState::disabled()
            .with_routing_group_repository_for_tests(repository),
    )
}

#[tokio::test]
async fn only_enabled_user_visible_groups_can_be_newly_selected() {
    let state = state();
    for id in [
        "",
        " ",
        "missing",
        "hidden",
        "disabled",
        "legacy",
        "malformed",
    ] {
        assert_eq!(
            validate_routing_group_patch(&state, None, Some(Some(id.to_string())))
                .await
                .unwrap_err()
                .status(),
            StatusCode::BAD_REQUEST,
            "id={id}"
        );
    }
    assert_eq!(
        validate_routing_group_patch(&state, None, Some(Some(" public ".to_string())))
            .await
            .unwrap(),
        Some(Some("public".to_string()))
    );
    let unavailable = AppState::new()
        .unwrap()
        .with_data_state_for_tests(crate::data::GatewayDataState::disabled());
    assert_eq!(
        validate_routing_group_patch(&unavailable, None, Some(Some("public".into())))
            .await
            .unwrap_err()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
async fn unchanged_or_cleared_choices_do_not_require_current_visibility_or_catalog_access() {
    let state = AppState::new()
        .unwrap()
        .with_data_state_for_tests(crate::data::GatewayDataState::disabled());
    let current = json!({"routing_group_id": "hidden"});
    for patch in [None, Some(None), Some(Some("hidden".to_string()))] {
        assert_eq!(
            validate_routing_group_patch(&state, Some(&current), patch.clone())
                .await
                .unwrap(),
            patch
        );
    }
}

#[test]
fn feature_patch_does_not_carry_a_pre_read_routing_selection() {
    assert_eq!(
        normalize_api_key_feature_settings_patch(None).unwrap(),
        None
    );
    assert_eq!(
        normalize_api_key_feature_settings_patch(Some(None)).unwrap(),
        Some(None)
    );
    let patch = normalize_api_key_feature_settings_patch(Some(Some(json!({
        "routing_group_id": "stale-or-forged",
        "routing_group_name": "stale name",
        "chat_pii_redaction": {"enabled": false},
    }))))
    .unwrap()
    .flatten()
    .unwrap();
    assert!(patch.get("routing_group_id").is_none());
    assert!(patch.get("routing_group_name").is_none());
    assert_eq!(patch["chat_pii_redaction"]["enabled"], false);
}

#[test]
fn feature_updates_cannot_inject_replace_or_clear_a_routing_choice() {
    let current = json!({"routing_group_id": "saved", "chat_pii_redaction": {"enabled": false}});
    let injection = json!({"routing_group_id": "hidden", "routing_group_name": "forged", "chat_pii_redaction": {"enabled": true}});
    let created = merge_api_key_feature_settings(None, Some(Some(injection.clone())), None)
        .unwrap()
        .flatten()
        .unwrap();
    assert!(created.get("routing_group_id").is_none());
    assert!(created.get("routing_group_name").is_none());
    for feature_patch in [
        Some(injection),
        Some(json!({"routing_group_id": null})),
        None,
    ] {
        let updated = merge_api_key_feature_settings(Some(&current), Some(feature_patch), None)
            .unwrap()
            .flatten()
            .unwrap();
        assert_eq!(updated["routing_group_id"], "saved");
        assert!(updated.get("routing_group_name").is_none());
    }
    let untouched = merge_api_key_feature_settings(Some(&current), None, None).unwrap();
    assert_eq!(
        untouched, None,
        "name/rate/IP-only updates must leave settings untouched"
    );
}

#[test]
fn validated_top_level_selection_and_clear_preserve_other_feature_settings() {
    let current = json!({"routing_group_id": "saved", "chat_pii_redaction": {"enabled": false}, "another_setting": 7});
    let selected =
        merge_api_key_feature_settings(Some(&current), None, Some(Some("public".to_string())))
            .unwrap()
            .flatten()
            .unwrap();
    assert_eq!(selected["routing_group_id"], "public");
    assert_eq!(selected["another_setting"], 7);
    assert_eq!(selected["chat_pii_redaction"]["enabled"], false);
    let cleared = merge_api_key_feature_settings(Some(&selected), None, Some(None))
        .unwrap()
        .flatten()
        .unwrap();
    assert!(cleared.get("routing_group_id").is_none());
    assert_eq!(cleared["another_setting"], 7);
    let replacement = merge_api_key_feature_settings(
        None,
        Some(Some(json!({"routing_group_id": "hidden"}))),
        Some(Some("public".to_string())),
    )
    .unwrap()
    .flatten()
    .unwrap();
    assert_eq!(replacement, json!({"routing_group_id": "public"}));
}

#[tokio::test]
async fn names_are_resolved_from_the_catalog_without_persisting_a_name_snapshot() {
    let state = state();
    let names = routing_group_names(&state, true).await;
    let current = json!({"routing_group_id": "hidden", "routing_group_name": "stale"});
    let fields = routing_group_payload_fields(Some(&current), &names);
    assert_eq!(fields["routing_group_id"], "hidden");
    assert_eq!(fields["routing_group_name"], "hidden current name");
    let missing =
        routing_group_payload_fields(Some(&json!({"routing_group_id": "deleted"})), &names);
    assert_eq!(missing["routing_group_id"], "deleted");
    assert_eq!(missing["routing_group_name"], Value::Null);
    let default = routing_group_payload_fields(None, &names);
    assert_eq!(default["routing_group_id"], Value::Null);
    assert_eq!(default["routing_group_name"], Value::Null);
}
