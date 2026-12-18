use super::*;

#[test]
fn pending_schema_error_mentions_database_prepare_command() {
    let error = pending_schema_error(2, 20260413020000, "squash usage schema split");
    let message = error.to_string();
    assert!(message.contains("database schema is behind by 2 migration(s)"));
    assert!(message.contains("20260413020000"));
    assert!(message.contains("squash usage schema split"));
    assert!(message.contains("aether-gateway db prepare"));
}

#[test]
fn pending_backfills_error_mentions_database_prepare_command() {
    let message = pending_backfills_error(
        1,
        20260422110000,
        "backfill stats aggregate read path support",
    )
    .to_string();
    assert!(message.contains("database backfills are behind by 1 backfill(s)"));
    assert!(message.contains("20260422110000"));
    assert!(message.contains("backfill stats aggregate read path support"));
    assert!(message.contains("aether-gateway db prepare"));
    assert!(message.contains("before starting the service"));
}

#[tokio::test]
async fn ensure_database_schema_is_current_is_noop_without_database_pool() {
    let state = AppState::new().expect("state should build");
    ensure_database_schema_is_current(&state)
        .await
        .expect("disabled data backend should not block startup");
}

#[tokio::test]
async fn ensure_database_backfills_are_current_is_noop_without_database_pool() {
    let state = AppState::new().expect("state should build");
    ensure_database_backfills_are_current(&state)
        .await
        .expect("disabled data backend should not block startup");
}

#[tokio::test]
async fn auto_prepare_database_is_noop_without_database_pool() {
    let state = AppState::new().expect("state should build");
    crate::bootstrap::database::prepare_database_startup_requirements(
        &state,
        DatabaseModeArg::Auto,
    )
    .await
    .expect("disabled data backend should not block startup");
}

#[tokio::test]
async fn database_prepare_requires_database_url() {
    let data = test_args().data;
    let error = crate::bootstrap::database::run_database_prepare(&data)
        .await
        .expect_err("missing database URL should fail");
    assert!(error
        .to_string()
        .contains("AETHER_DATABASE_DRIVER/AETHER_DATABASE_URL"));
}

#[tokio::test]
async fn explicit_migrate_requires_database_url() {
    let args = test_args();
    let error = crate::bootstrap::database::run_explicit_migrations(&args)
        .await
        .expect_err("missing database URL should fail");
    let message = error.to_string();
    assert!(message.contains("AETHER_DATABASE_DRIVER/AETHER_DATABASE_URL"));
    assert!(message.contains("--migrate"));
}

#[tokio::test]
async fn explicit_migrate_does_not_depend_on_app_port_validation() {
    let mut args = test_args();
    args.app_port = 0;

    let error = crate::bootstrap::database::run_explicit_migrations(&args)
        .await
        .expect_err("missing database URL should fail before any app port validation");
    let message = error.to_string();
    assert!(message.contains("AETHER_DATABASE_DRIVER/AETHER_DATABASE_URL"));
    assert!(!message.contains("APP_PORT"));
}

#[tokio::test]
async fn explicit_backfills_require_database_url() {
    let args = test_args();
    let error = crate::bootstrap::database::run_explicit_backfills(&args)
        .await
        .expect_err("missing database URL should fail");
    let message = error.to_string();
    assert!(message.contains("AETHER_DATABASE_DRIVER/AETHER_DATABASE_URL"));
    assert!(message.contains("--apply-backfills"));
}
