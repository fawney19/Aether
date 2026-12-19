use super::{is_interactive_export_private_system_config_key, AdminAppState, SystemExportMode};
use aether_data_contracts::repository::global_models::{
    StoredAdminGlobalModel, StoredAdminProviderModel,
};
use aether_data_runtime::repository::global_models::InMemoryGlobalModelReadRepository;
use std::sync::Arc;

#[test]
fn export_modes_keep_interactive_and_recovery_credentials_separate() {
    assert!(!SystemExportMode::InteractiveDownload.credentials_are_exported());
    assert_eq!(
        SystemExportMode::InteractiveDownload.users_export_version(),
        "1.6"
    );
    assert_eq!(
        SystemExportMode::RecoveryBackup.users_export_version(),
        "1.5"
    );
    assert!(SystemExportMode::RecoveryBackup.credentials_are_exported());
    assert!(!SystemExportMode::InteractiveDownload.preserves_active_state());
    assert!(SystemExportMode::RollbackCheckpoint.preserves_active_state());
    assert!(!SystemExportMode::RollbackCheckpoint.credentials_are_exported());
}

#[test]
fn system_export_only_includes_roles_that_can_be_restored() {
    for mode in [
        SystemExportMode::InteractiveDownload,
        SystemExportMode::RollbackCheckpoint,
        SystemExportMode::RecoveryBackup,
    ] {
        assert!(mode.includes_user_role("user"));
        assert!(!mode.includes_user_role("admin"));
        assert_eq!(
            mode.includes_user_role(" Audit_Admin "),
            mode == SystemExportMode::RecoveryBackup
        );
    }
}

#[test]
fn interactive_system_export_omits_credential_companion_fields() {
    for key in [
        "backup_s3_access_key_id",
        "smtp_user",
        "turnstile_site_key",
        "backup_s3_last_slot",
    ] {
        assert!(is_interactive_export_private_system_config_key(key));
    }
    assert!(!is_interactive_export_private_system_config_key(
        "site_name"
    ));
}

#[tokio::test]
async fn system_transfer_model_queries_read_every_page() {
    let global_models = (0..3)
        .map(|index| {
            StoredAdminGlobalModel::new(
                format!("global-{index}"),
                format!("model-{index}"),
                format!("Model {index}"),
                true,
                None,
                None,
                None,
                None,
                0,
                0,
                0,
                Some(index),
                None,
            )
            .expect("test global model should be valid")
        })
        .collect::<Vec<_>>();
    let provider_models = (0..3)
        .map(|index| StoredAdminProviderModel {
            id: format!("provider-model-{index}"),
            provider_id: "provider-1".to_string(),
            global_model_id: format!("global-{index}"),
            provider_model_name: format!("upstream-model-{index}"),
            provider_model_mappings: None,
            price_per_request: None,
            tiered_pricing: None,
            supports_vision: None,
            supports_function_calling: None,
            supports_streaming: None,
            supports_extended_thinking: None,
            supports_image_generation: None,
            is_active: true,
            is_available: true,
            config: None,
            created_at_unix_ms: Some(index),
            updated_at_unix_secs: None,
            global_model_name: Some(format!("model-{index}")),
            global_model_display_name: Some(format!("Model {index}")),
            global_model_default_price_per_request: None,
            global_model_default_tiered_pricing: None,
            global_model_supported_capabilities: None,
            global_model_config: None,
        })
        .collect::<Vec<_>>();
    let repository = Arc::new(
        InMemoryGlobalModelReadRepository::seed(Vec::new())
            .with_admin_global_models(global_models)
            .with_admin_provider_models(provider_models),
    );
    let app = crate::AppState::new()
        .expect("test app state should build")
        .with_data_state_for_tests(
            crate::data::GatewayDataState::disabled()
                .with_global_model_repository_for_tests(repository),
        );
    let state = AdminAppState::new(&app);

    let global_models = state
        .list_all_admin_global_models_for_system_transfer_with_page_limit(2)
        .await
        .expect("all global-model pages should load");
    let provider_models = state
        .list_all_admin_provider_models_for_system_transfer_with_page_limit("provider-1", 2)
        .await
        .expect("all provider-model pages should load");

    let export = state
        .list_admin_provider_models_by_provider_ids(&[
            "provider-1".to_string(),
            "no-models".to_string(),
            "provider-1".to_string(),
        ])
        .await
        .expect("export reads all models in one snapshot");
    assert_eq!(export, provider_models);
    assert!(state
        .list_admin_provider_models_by_provider_ids(&["no-models".to_string()])
        .await
        .expect("a provider with no models can be exported")
        .is_empty());
    assert_eq!(global_models.len(), 3);
    assert_eq!(provider_models.len(), 3);
    assert_eq!(
        global_models
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>(),
        vec!["global-0", "global-1", "global-2"]
    );
    assert_eq!(
        provider_models
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>(),
        vec!["provider-model-2", "provider-model-1", "provider-model-0"]
    );
}
