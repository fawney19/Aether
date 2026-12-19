use super::*;

#[tokio::test]
#[ignore = "requires AETHER_TEST_DATABASE_URL and connection-local temporary tables"]
async fn live_background_task_pages_preserve_filters_global_stats_and_detail() {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(&std::env::var("AETHER_TEST_DATABASE_URL").unwrap())
        .await
        .unwrap();
    crate::run_migrations(&pool).await.unwrap();
    sqlx::raw_sql(
        r#"
        CREATE TEMP TABLE background_task_runs (LIKE public.background_task_runs INCLUDING ALL);
        INSERT INTO background_task_runs
          (id, task_key, kind, "trigger", status, created_by, created_at_unix_secs,
           updated_at_unix_secs, payload_json, result_json, error_message)
        VALUES
          ('a', 'sync.a', 'scheduled', 'scheduler', 'running', 'system', 123, 125, NULL, NULL, NULL),
          ('b', 'sync.b', 'on_demand', 'manual', 'running', 'admin', 123, 125, NULL, NULL, NULL),
          ('c', 'sync.c', 'on_demand', 'manual', 'failed', 'private', 123, 125,
           '{"scope":"users"}', '{"total":100}', 'background_task_failed'),
          ('d', 'job.d', 'on_demand', 'manual', 'failed', 'admin', 123, 125, NULL, NULL, NULL);
        "#,
    )
    .execute(&pool)
    .await
    .unwrap();
    let repo = SqlxBackgroundTaskRepository::new(pool);
    let mut filter = BackgroundTaskListQuery {
        task_key_substring: Some("SYNC".to_owned()),
        kind: Some(BackgroundTaskKind::OnDemand),
        trigger: Some("manual".to_owned()),
        limit: 1,
        ..Default::default()
    };
    let first = repo.list_run_summaries(&filter).await.unwrap();
    assert_eq!(first.total, 2);
    let item = &first.items[0];
    assert_eq!(item.id, "c");
    assert!(item.has_payload && item.has_result && item.has_error);
    assert!(item.created_by.is_none());
    let full = repo.list_runs(&filter).await.unwrap();
    assert_eq!(full.total, 2);
    assert_eq!(&BackgroundTaskListItem::from(&full.items[0]), item);
    assert_eq!(
        full.items[0].payload_json.as_ref().unwrap()["scope"],
        "users"
    );
    assert_eq!(repo.find_run("c").await.unwrap().unwrap(), full.items[0]);
    filter.offset = 1;
    let second = repo.list_run_summaries(&filter).await.unwrap();
    assert_eq!(second.items[0].id, "b");
    assert!(
        !second.items[0].has_payload && !second.items[0].has_result && !second.items[0].has_error
    );
    filter.status = Some(BackgroundTaskStatus::Running);
    let end = repo.list_run_summaries(&filter).await.unwrap();
    assert_eq!(end.total, 1);
    assert!(end.items.is_empty());
    filter.offset = 0;
    filter.status = Some(BackgroundTaskStatus::Cancelled);
    assert_eq!(
        repo.list_run_summaries(&filter).await.unwrap(),
        BackgroundTaskListPage::default()
    );
    let stats = repo.summarize_runs().await.unwrap();
    assert_eq!((stats.total, stats.running_count), (4, 2));
    assert_eq!(stats.by_status["failed"], 2);
    assert_eq!(stats.by_status["running"], 2);
    assert_eq!(stats.by_kind["on_demand"], 3);
    assert_eq!(stats.by_kind["scheduled"], 1);
    assert!(repo.request_cancel("b", 130).await.unwrap());
    assert!(!repo.request_cancel("b", 131).await.unwrap());
    assert!(!repo.request_cancel("c", 131).await.unwrap());
    assert!(!repo.request_cancel("unknown", 131).await.unwrap());
    let cancelled = repo.find_run("b").await.unwrap().unwrap();
    assert!(cancelled.cancel_requested);
    assert_eq!(cancelled.updated_at_unix_secs, 130);
    assert!(!repo.find_run("c").await.unwrap().unwrap().cancel_requested);
}
