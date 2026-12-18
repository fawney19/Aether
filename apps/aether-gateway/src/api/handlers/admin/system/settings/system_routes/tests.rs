use super::*;

#[tokio::test]
async fn admin_system_import_lock_serializes_and_releases_imports() {
    let app = crate::AppState::new().expect("app state should build");
    let state = AdminAppState::new(&app);

    let first = acquire_admin_system_import_lock(&state)
        .await
        .expect("first import should acquire the lock");
    let conflict = acquire_admin_system_import_lock(&state)
        .await
        .expect_err("concurrent import must be rejected");
    assert_eq!(conflict.status(), http::StatusCode::CONFLICT);

    release_admin_system_import_lock(&state, &first).await;
    let second = acquire_admin_system_import_lock(&state)
        .await
        .expect("lock should be reusable after release");
    release_admin_system_import_lock(&state, &second).await;
}

#[test]
fn manual_cleanup_request_defaults_to_policy_targets() {
    let options = parse_manual_usage_cleanup_request(None).expect("default request is valid");

    assert_eq!(options.mode, ManualUsageCleanupMode::Policy);
    assert_eq!(options.requested_older_than_days, None);
    assert_eq!(options.targets, UsageCleanupTargets::all_policy_targets());
}

#[test]
fn manual_cleanup_request_treats_zero_days_as_before_now_body_only() {
    let body = Bytes::from_static(br#"{"older_than_days":0}"#);

    let options =
        parse_manual_usage_cleanup_request(Some(&body)).expect("before-now request is valid");

    assert_eq!(options.mode, ManualUsageCleanupMode::BeforeNow);
    assert_eq!(options.requested_older_than_days, None);
    assert_eq!(options.targets, UsageCleanupTargets::body_targets());
}

#[test]
fn manual_cleanup_request_rejects_before_now_headers() {
    let body = Bytes::from_static(br#"{"mode":"before_now","targets":["headers"]}"#);

    assert!(parse_manual_usage_cleanup_request(Some(&body)).is_err());
}

#[test]
fn manual_cleanup_preview_query_decodes_comma_separated_targets() {
    let options = parse_manual_usage_cleanup_query_options(
        Some("mode=before_now&targets=detail_body%2Ccompressed_body"),
        None,
    )
    .expect("encoded targets query is valid");

    assert_eq!(options.mode, ManualUsageCleanupMode::BeforeNow);
    assert_eq!(options.targets, UsageCleanupTargets::body_targets());
}

#[test]
fn manual_cleanup_request_rejects_non_object_body() {
    let body = Bytes::from_static(br#"[]"#);

    assert!(parse_manual_usage_cleanup_request(Some(&body)).is_err());
}

#[test]
fn sensitive_system_exports_are_never_cacheable() {
    let response = sensitive_system_export_response(Json(json!({})).into_response());

    assert_eq!(
        response.headers().get(http::header::CACHE_CONTROL),
        Some(&http::HeaderValue::from_static("no-store"))
    );
}
