use aether_data_contracts::repository::routing_profiles::{
    CreateRoutingGroupBindingRecord, CreateRoutingGroupRecord, RoutingGroupWriteRepository,
    StoredRoutingGroupBinding, StoredRoutingGroupVersion,
};
use aether_data_contracts::DataLayerError;
use aether_data_runtime::repository::routing_profiles::InMemoryRoutingGroupRepository;
use async_trait::async_trait;
use serde_json::json;

use super::*;

struct FailingRoutingGroupRepository {
    id_lookup_is_missing: bool,
}

impl FailingRoutingGroupRepository {
    fn failure<T>() -> Result<T, DataLayerError> {
        Err(DataLayerError::Sql(
            "routing repository unavailable".to_string(),
        ))
    }
}

#[async_trait]
impl RoutingGroupReadRepository for FailingRoutingGroupRepository {
    async fn list_routing_groups(&self) -> Result<Vec<StoredRoutingGroup>, DataLayerError> {
        Self::failure()
    }

    async fn find_routing_group(
        &self,
        lookup: RoutingGroupLookupKey<'_>,
    ) -> Result<Option<StoredRoutingGroup>, DataLayerError> {
        if self.id_lookup_is_missing && matches!(lookup, RoutingGroupLookupKey::Id(_)) {
            return Ok(None);
        }
        Self::failure()
    }

    async fn list_routing_group_bindings(
        &self,
        _query: &RoutingGroupBindingQuery,
    ) -> Result<Vec<StoredRoutingGroupBinding>, DataLayerError> {
        Self::failure()
    }

    async fn list_routing_group_versions(
        &self,
        _group_id: &str,
    ) -> Result<Vec<StoredRoutingGroupVersion>, DataLayerError> {
        Self::failure()
    }
}

#[tokio::test]
async fn public_groups_allow_authenticated_selection_but_visibility_is_opt_in() {
    let repository = InMemoryRoutingGroupRepository::default();
    for (id, config, enabled) in [
        ("public", json!({ "user_visible": true }), true),
        ("private", json!({ "user_visible": false }), true),
        ("legacy", json!({}), true),
        ("malformed", json!({ "user_visible": "true" }), true),
        ("disabled", json!({ "user_visible": true }), false),
    ] {
        repository
            .create_routing_group(CreateRoutingGroupRecord {
                id: id.into(),
                name: format!("{id}-name"),
                description: None,
                enabled,
                is_system_default: false,
                sort_order: 0,
                config_json: config,
                version: 1,
                created_at: 1,
                updated_at: 1,
                published_at: None,
            })
            .await
            .unwrap();
    }
    for (user_id, api_key_id) in [(Some("user-1"), None), (None, Some("key-1"))] {
        for explicit in ["public", "public-name"] {
            let selected = select_gateway_routing_group(
                &repository,
                GatewayRoutingSelectionInput {
                    explicit_group: Some(explicit),
                    user_id,
                    api_key_id,
                    user_group_ids: &[],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            assert_eq!(selected.group.unwrap().id, "public");
        }
    }
    for id in ["private", "legacy", "malformed"] {
        assert_eq!(
            select_gateway_routing_group(
                &repository,
                GatewayRoutingSelectionInput {
                    explicit_group: Some(id),
                    user_id: Some("user-1"),
                    ..Default::default()
                }
            )
            .await
            .unwrap_err(),
            GatewayRoutingSelectionError::Forbidden(id.into())
        );
    }
    assert_eq!(
        select_gateway_routing_group(
            &repository,
            GatewayRoutingSelectionInput {
                explicit_group: Some("disabled"),
                user_id: Some("user-1"),
                ..Default::default()
            }
        )
        .await
        .unwrap_err(),
        GatewayRoutingSelectionError::Disabled("disabled".into())
    );
    assert_eq!(
        select_gateway_routing_group(
            &repository,
            GatewayRoutingSelectionInput {
                explicit_group: Some("public"),
                ..Default::default()
            }
        )
        .await
        .unwrap_err(),
        GatewayRoutingSelectionError::Forbidden("public".into())
    );
}

#[tokio::test]
async fn api_key_selected_public_group_precedes_bindings_and_header_precedes_saved_choice() {
    let repository = InMemoryRoutingGroupRepository::default();
    for (id, visible) in [
        ("selected", true),
        ("header", true),
        ("private-default", false),
    ] {
        repository
            .create_routing_group(CreateRoutingGroupRecord {
                id: id.into(),
                name: id.into(),
                description: None,
                enabled: true,
                is_system_default: false,
                sort_order: 0,
                config_json: json!({ "user_visible": visible }),
                version: 1,
                created_at: 1,
                updated_at: 1,
                published_at: None,
            })
            .await
            .unwrap();
    }
    repository
        .create_routing_group_binding(CreateRoutingGroupBindingRecord {
            id: "admin-default".into(),
            group_id: "private-default".into(),
            subject_type: RoutingGroupBindingSubject::ApiKey,
            subject_id: "key-1".into(),
            is_default: true,
            allow_explicit_select: true,
            created_at: 1,
            updated_at: 1,
        })
        .await
        .unwrap();

    for (explicit, preferred, expected, source) in [
        (None, Some("selected"), "selected", "api_key_selection"),
        (
            Some("header"),
            Some("selected"),
            "header",
            "explicit_header",
        ),
        // An explicit authorized request overrides an invalid saved choice.
        (Some("header"), Some("missing"), "header", "explicit_header"),
        (
            Some("private-default"),
            Some("selected"),
            "private-default",
            "explicit_header",
        ),
        (None, None, "private-default", "api_key_default"),
    ] {
        let selection = select_gateway_routing_group(
            &repository,
            GatewayRoutingSelectionInput {
                explicit_group: explicit,
                preferred_group: preferred,
                api_key_id: Some("key-1"),
                user_id: Some("user-1"),
                user_group_ids: &[],
            },
        )
        .await
        .unwrap();
        assert_eq!(selection.group.unwrap().id, expected);
        assert_eq!(selection.source, source);
    }
}

#[tokio::test]
async fn unavailable_api_key_group_selection_fails_closed_without_default_fallback() {
    let repository = InMemoryRoutingGroupRepository::default();
    for (id, visible, enabled, is_default) in [
        ("private-default", false, true, true),
        ("disabled", true, false, false),
    ] {
        repository
            .create_routing_group(CreateRoutingGroupRecord {
                id: id.into(),
                name: format!("{id}-name"),
                description: None,
                enabled,
                is_system_default: is_default,
                sort_order: 0,
                config_json: json!({ "user_visible": visible }),
                version: 1,
                created_at: 1,
                updated_at: 1,
                published_at: None,
            })
            .await
            .unwrap();
    }
    for (id, error) in [
        (
            "private-default",
            GatewayRoutingSelectionError::Forbidden("private-default".into()),
        ),
        (
            "disabled",
            GatewayRoutingSelectionError::Disabled("disabled".into()),
        ),
        (
            "missing",
            GatewayRoutingSelectionError::NotFound("missing".into()),
        ),
        // Saved selections are stable IDs, not mutable group names.
        (
            "private-default-name",
            GatewayRoutingSelectionError::NotFound("private-default-name".into()),
        ),
    ] {
        assert_eq!(
            select_gateway_routing_group(
                &repository,
                GatewayRoutingSelectionInput {
                    preferred_group: Some(id),
                    user_id: Some("user-1"),
                    ..Default::default()
                }
            )
            .await
            .unwrap_err(),
            error
        );
    }
}

#[tokio::test]
async fn selects_api_key_default_binding() {
    let repository = InMemoryRoutingGroupRepository::default();
    repository
        .create_routing_group(CreateRoutingGroupRecord {
            id: "group-1".to_string(),
            name: "default".to_string(),
            description: None,
            enabled: true,
            is_system_default: false,
            sort_order: 0,
            config_json: json!({}),
            version: 1,
            created_at: 1,
            updated_at: 1,
            published_at: None,
        })
        .await
        .unwrap();
    repository
        .create_routing_group_binding(CreateRoutingGroupBindingRecord {
            id: "binding-1".to_string(),
            group_id: "group-1".to_string(),
            subject_type: RoutingGroupBindingSubject::ApiKey,
            subject_id: "api-key-1".to_string(),
            is_default: true,
            allow_explicit_select: true,
            created_at: 1,
            updated_at: 1,
        })
        .await
        .unwrap();

    let selection = select_gateway_routing_group(
        &repository,
        GatewayRoutingSelectionInput {
            explicit_group: None,
            preferred_group: None,
            user_id: None,
            api_key_id: Some("api-key-1"),
            user_group_ids: &[],
        },
    )
    .await
    .unwrap();

    assert_eq!(selection.source, "api_key_default");
    assert_eq!(selection.group.unwrap().id, "group-1");
}

#[tokio::test]
async fn selects_system_default_when_no_bindings_exist() {
    let repository = InMemoryRoutingGroupRepository::default();
    repository
        .create_routing_group(CreateRoutingGroupRecord {
            id: "system-default".to_string(),
            name: "system-default".to_string(),
            description: None,
            enabled: true,
            is_system_default: true,
            sort_order: 0,
            config_json: json!({}),
            version: 1,
            created_at: 1,
            updated_at: 1,
            published_at: None,
        })
        .await
        .unwrap();

    let selection = select_gateway_routing_group(
        &repository,
        GatewayRoutingSelectionInput {
            explicit_group: None,
            preferred_group: None,
            user_id: Some("user-1"),
            api_key_id: Some("api-key-1"),
            user_group_ids: &["user-group-1".to_string()],
        },
    )
    .await
    .unwrap();

    assert_eq!(selection.source, "system_default");
    assert_eq!(selection.group.unwrap().id, "system-default");
}

#[tokio::test]
async fn selects_explicit_group_allowed_by_user_group_binding() {
    let repository = InMemoryRoutingGroupRepository::default();
    repository
        .create_routing_group(CreateRoutingGroupRecord {
            id: "private-group".to_string(),
            name: "private".to_string(),
            description: None,
            enabled: true,
            is_system_default: false,
            sort_order: 0,
            config_json: json!({ "user_visible": false }),
            version: 1,
            created_at: 1,
            updated_at: 1,
            published_at: None,
        })
        .await
        .unwrap();
    repository
        .create_routing_group_binding(CreateRoutingGroupBindingRecord {
            id: "binding-explicit".to_string(),
            group_id: "private-group".to_string(),
            subject_type: RoutingGroupBindingSubject::UserGroup,
            subject_id: "team-1".to_string(),
            is_default: false,
            allow_explicit_select: true,
            created_at: 1,
            updated_at: 1,
        })
        .await
        .unwrap();

    let selection = select_gateway_routing_group(
        &repository,
        GatewayRoutingSelectionInput {
            explicit_group: Some("private-group"),
            preferred_group: None,
            user_id: Some("user-1"),
            api_key_id: Some("api-key-1"),
            user_group_ids: &["team-1".to_string()],
        },
    )
    .await
    .unwrap();

    assert_eq!(selection.source, "explicit_header");
    assert_eq!(selection.group.unwrap().id, "private-group");
}

#[tokio::test]
async fn rejects_explicit_group_that_does_not_exist() {
    let repository = InMemoryRoutingGroupRepository::default();

    let error = select_gateway_routing_group(
        &repository,
        GatewayRoutingSelectionInput {
            explicit_group: Some("missing"),
            preferred_group: None,
            user_id: Some("user-1"),
            api_key_id: Some("api-key-1"),
            user_group_ids: &[],
        },
    )
    .await
    .unwrap_err();

    assert_eq!(
        error,
        GatewayRoutingSelectionError::NotFound("missing".to_string())
    );
}

#[tokio::test]
async fn propagates_explicit_name_lookup_failure_after_missing_id() {
    let repository = FailingRoutingGroupRepository {
        id_lookup_is_missing: true,
    };

    let error = select_gateway_routing_group(
        &repository,
        GatewayRoutingSelectionInput {
            explicit_group: Some("group-name"),
            preferred_group: None,
            user_id: Some("user-1"),
            api_key_id: Some("api-key-1"),
            user_group_ids: &[],
        },
    )
    .await
    .unwrap_err();

    assert_eq!(
        error,
        GatewayRoutingSelectionError::Repository(
            "sql error: routing repository unavailable".to_string()
        )
    );
}

#[tokio::test]
async fn propagates_implicit_binding_lookup_failure() {
    let repository = FailingRoutingGroupRepository {
        id_lookup_is_missing: false,
    };

    let error = select_gateway_routing_group(
        &repository,
        GatewayRoutingSelectionInput {
            explicit_group: None,
            preferred_group: None,
            user_id: Some("user-1"),
            api_key_id: Some("api-key-1"),
            user_group_ids: &[],
        },
    )
    .await
    .unwrap_err();

    assert_eq!(
        error,
        GatewayRoutingSelectionError::Repository(
            "sql error: routing repository unavailable".to_string()
        )
    );
}

#[tokio::test]
async fn rejects_explicit_disabled_group() {
    let repository = InMemoryRoutingGroupRepository::default();
    repository
        .create_routing_group(CreateRoutingGroupRecord {
            id: "disabled-group".to_string(),
            name: "disabled".to_string(),
            description: None,
            enabled: false,
            is_system_default: false,
            sort_order: 0,
            config_json: json!({}),
            version: 1,
            created_at: 1,
            updated_at: 1,
            published_at: None,
        })
        .await
        .unwrap();

    let error = select_gateway_routing_group(
        &repository,
        GatewayRoutingSelectionInput {
            explicit_group: Some("disabled-group"),
            preferred_group: None,
            user_id: Some("user-1"),
            api_key_id: Some("api-key-1"),
            user_group_ids: &[],
        },
    )
    .await
    .unwrap_err();

    assert_eq!(
        error,
        GatewayRoutingSelectionError::Disabled("disabled-group".to_string())
    );
}

#[tokio::test]
async fn rejects_explicit_group_without_binding_permission() {
    let repository = InMemoryRoutingGroupRepository::default();
    repository
        .create_routing_group(CreateRoutingGroupRecord {
            id: "private-group".to_string(),
            name: "private".to_string(),
            description: None,
            enabled: true,
            is_system_default: false,
            sort_order: 0,
            config_json: json!({}),
            version: 1,
            created_at: 1,
            updated_at: 1,
            published_at: None,
        })
        .await
        .unwrap();
    repository
        .create_routing_group_binding(CreateRoutingGroupBindingRecord {
            id: "binding-1".to_string(),
            group_id: "private-group".to_string(),
            subject_type: RoutingGroupBindingSubject::ApiKey,
            subject_id: "api-key-1".to_string(),
            is_default: true,
            allow_explicit_select: false,
            created_at: 1,
            updated_at: 1,
        })
        .await
        .unwrap();

    let error = select_gateway_routing_group(
        &repository,
        GatewayRoutingSelectionInput {
            explicit_group: Some("private-group"),
            preferred_group: None,
            user_id: Some("user-1"),
            api_key_id: Some("api-key-1"),
            user_group_ids: &[],
        },
    )
    .await
    .unwrap_err();

    assert_eq!(
        error,
        GatewayRoutingSelectionError::Forbidden("private-group".to_string())
    );
}
