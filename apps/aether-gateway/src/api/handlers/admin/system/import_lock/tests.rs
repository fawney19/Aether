use super::*;

#[tokio::test]
async fn completed_admin_system_import_releases_lease_for_reuse() {
    let app = AppState::new().expect("app state should build");

    let result = execute_admin_system_import_exclusively(&app, async { 42_u8 })
        .await
        .expect("import should complete");
    assert_eq!(result, 42);

    let lease = try_acquire_admin_system_import_lease(&app)
        .await
        .expect("completed import should release its lease");
    release_admin_system_import_lease(&app, &lease).await;
}

#[tokio::test]
async fn cancelled_admin_system_import_releases_lease_without_waiting_for_ttl() {
    let app = AppState::new().expect("app state should build");
    let task_app = app.clone();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        execute_admin_system_import_exclusively(&task_app, async move {
            let _ = started_tx.send(());
            std::future::pending::<()>().await;
        })
        .await
    });
    started_rx
        .await
        .expect("operation should start after acquiring the lease");

    task.abort();
    let _ = task.await;

    let lease = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            match try_acquire_admin_system_import_lease(&app).await {
                Ok(lease) => break lease,
                Err(AdminSystemImportLockError::Conflict) => tokio::task::yield_now().await,
                Err(error) => panic!("unexpected lock acquisition error: {error:?}"),
            }
        }
    })
    .await
    .expect("cancelled import should release its lease promptly");
    release_admin_system_import_lease(&app, &lease).await;
}
