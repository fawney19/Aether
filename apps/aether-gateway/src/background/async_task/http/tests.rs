use axum::response::IntoResponse;

use super::{
    apply_safe_video_response_metadata, build_video_task_video_response,
    resolve_public_video_target, safe_video_content_type, safe_video_filename,
    VideoTaskVideoSource,
};
use crate::AppState;

#[tokio::test]
async fn video_redirect_response_accepts_public_target() {
    let state = AppState::new().expect("gateway state should build");
    let target = "https://8.8.8.8/video.mp4";

    let response = build_video_task_video_response(
        &state,
        "task-public-redirect",
        VideoTaskVideoSource::Redirect {
            url: url::Url::parse(target).expect("public target should parse"),
        },
    )
    .await
    .expect("public redirect should build");

    assert_eq!(
        response.status(),
        axum::http::StatusCode::TEMPORARY_REDIRECT
    );
    assert_eq!(
        response
            .headers()
            .get(axum::http::header::LOCATION)
            .and_then(|value| value.to_str().ok()),
        Some(target)
    );
}

#[tokio::test]
async fn video_redirect_response_rejects_private_and_reserved_targets() {
    let state = AppState::new().expect("gateway state should build");

    for raw_url in [
        "http://127.0.0.1/video.mp4",
        "http://169.254.169.254/latest/meta-data",
        "http://10.0.0.1/video.mp4",
        "http://[::1]/video.mp4",
    ] {
        let error = build_video_task_video_response(
            &state,
            "task-rejected-redirect",
            VideoTaskVideoSource::Redirect {
                url: url::Url::parse(raw_url).expect("target should parse"),
            },
        )
        .await
        .expect_err("private or reserved redirect target should be rejected");

        assert_eq!(
            error.into_response().status(),
            axum::http::StatusCode::BAD_GATEWAY,
            "unexpected status for {raw_url}"
        );
    }
}

#[tokio::test]
async fn video_target_resolution_rejects_private_and_reserved_ip_literals() {
    for raw_url in [
        "http://127.0.0.1/video.mp4",
        "http://169.254.169.254/latest/meta-data",
        "http://10.0.0.1/video.mp4",
        "http://[::1]/video.mp4",
        "http://[::ffff:127.0.0.1]/video.mp4",
    ] {
        let url = url::Url::parse(raw_url).unwrap();
        assert!(
            resolve_public_video_target(&url).await.is_err(),
            "target should be rejected: {raw_url}"
        );
    }
}

#[tokio::test]
async fn video_target_resolution_accepts_public_ip_literals() {
    for raw_url in [
        "https://8.8.8.8/video.mp4",
        "https://[2606:4700:4700::1111]/video.mp4",
    ] {
        let url = url::Url::parse(raw_url).unwrap();
        assert!(
            resolve_public_video_target(&url).await.is_ok(),
            "target should be accepted: {raw_url}"
        );
    }
}

#[tokio::test]
async fn video_preview_streams_the_body_with_private_metadata() {
    let upstream = axum::http::Response::builder()
        .status(200)
        .header("content-type", "video/mp4")
        .header("content-length", "7")
        .header("content-location", "https://media.example.org/asset.mp4")
        .header("cache-control", "public")
        .body("example")
        .unwrap();
    let response = super::video_stream_response("task", upstream.into(), "task.mp4").unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    assert_eq!(response.headers()["content-type"], "video/mp4");
    assert!(!response.headers().contains_key("content-length"));
    assert!(!response.headers().contains_key("content-location"));
    let body = axum::body::to_bytes(response.into_body(), 1024)
        .await
        .unwrap();
    assert_eq!(body.as_ref(), b"example");
}

#[test]
fn video_response_metadata_rejects_active_content_and_sanitizes_filename() {
    assert!(safe_video_content_type("video/mp4").is_some());
    assert!(safe_video_content_type("video/webm; charset=binary").is_some());
    assert!(safe_video_content_type("video/").is_none());
    assert!(safe_video_content_type("video/; charset=binary").is_none());
    assert!(safe_video_content_type("text/html").is_none());
    assert!(safe_video_content_type("video/mp4\r\nx-test: injected").is_none());
    assert_eq!(
        safe_video_filename("video_123.mp4\"; filename=\"attack.html"),
        "video_123.mp4___filename__attack.html"
    );
    assert_eq!(safe_video_filename(&"x".repeat(1024)).len(), 255);

    let mut upstream = axum::http::HeaderMap::new();
    upstream.insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("text/html"),
    );
    upstream.insert(
        axum::http::header::CONTENT_LENGTH,
        axum::http::HeaderValue::from_static("999999"),
    );
    let mut outbound = upstream.clone();
    apply_safe_video_response_metadata(
        &mut outbound,
        &upstream,
        "video.mp4\"; filename=\"attack.html",
    )
    .expect("video metadata should build");

    assert_eq!(
        outbound
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("application/octet-stream")
    );
    assert!(outbound.get(axum::http::header::CONTENT_LENGTH).is_none());
    assert_eq!(
        outbound
            .get(axum::http::header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|value| value.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        outbound
            .get(axum::http::header::CONTENT_DISPOSITION)
            .and_then(|value| value.to_str().ok()),
        Some("inline; filename=\"video.mp4___filename__attack.html\"")
    );
}
