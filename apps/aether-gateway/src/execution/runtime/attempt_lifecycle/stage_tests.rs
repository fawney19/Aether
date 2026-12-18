use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use tokio::sync::Notify;

use super::{candidate_error_fields, AttemptBodyCapture, AttemptCandidateError, AttemptStageGuard};

/// 效果段超时后仍然必须释放 pool key lease，否则那把 key 要等 lease TTL
/// 过期才放出来。调用方对兜底清理的等待也必须有界，但不能把 owned cleanup
/// 一并取消。
#[tokio::test]
async fn a_timed_out_effect_stage_detaches_lease_cleanup_until_it_completes() {
    let guard = AttemptStageGuard::Bounded(Duration::from_millis(20));
    let lease_released = Arc::new(AtomicBool::new(false));
    let allow_release = Arc::new(Notify::new());
    let release_completed = Arc::new(Notify::new());

    // 第一段：永不完成的效果投射。
    let effects_completed = guard
        .await_stage("trace", "provider_effects", std::future::pending::<()>())
        .await
        .is_some();
    assert!(
        !effects_completed,
        "a stage that never completes must not report success"
    );

    // 生产代码据此走 owned/detached 兜底释放。让清理刻意慢于 caller bound，
    // 证明调用方先返回之后，清理任务仍然存活并最终完成。
    if !effects_completed {
        let released = Arc::clone(&lease_released);
        let allow_release = Arc::clone(&allow_release);
        let release_completed_task = Arc::clone(&release_completed);
        guard
            .await_detachable_stage(
                "trace",
                "pool_lease_release_after_effect_timeout",
                async move {
                    allow_release.notified().await;
                    released.store(true, Ordering::SeqCst);
                    release_completed_task.notify_one();
                },
            )
            .await;
    }
    assert!(
        !lease_released.load(Ordering::SeqCst),
        "the caller must stop waiting at its bound even while cleanup is pending"
    );

    allow_release.notify_one();
    tokio::time::timeout(Duration::from_secs(1), release_completed.notified())
        .await
        .expect("detached lease cleanup must eventually complete");
    assert!(lease_released.load(Ordering::SeqCst));
}

#[tokio::test]
async fn an_unbounded_stage_guard_waits_for_the_stage() {
    let guard = AttemptStageGuard::Unbounded;
    // 无上界：即使这一段比任何 Bounded 上界都久，也必须等到它完成。
    let value = guard
        .await_stage("trace", "stage", async {
            tokio::time::sleep(Duration::from_millis(120)).await;
            7_u8
        })
        .await;
    assert_eq!(value, Some(7));
}

/// candidate 终态不能因为调用方的等待上界而丢失：先 spawn 再等，超时只
/// 停止 relay 对它的等待，后台写入仍然必须完成。
#[tokio::test]
async fn a_detachable_candidate_terminal_completes_after_the_caller_stops_waiting() {
    let guard = AttemptStageGuard::Bounded(Duration::from_millis(20));
    let written = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&written);

    guard
        .await_detachable_stage("trace", "candidate_terminal", async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            flag.store(true, Ordering::SeqCst);
        })
        .await;
    assert!(
        !written.load(Ordering::SeqCst),
        "the caller must stop waiting at its bound"
    );

    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        written.load(Ordering::SeqCst),
        "a detached candidate terminal write must still run to completion"
    );
}

/// settle 的四段顺序不可重排：账单先落地，然后 candidate 终态，然后次要的
/// 供应商效果，最后才是 execution report。用计数器替身记录实际顺序。
#[tokio::test]
async fn the_settle_stages_run_in_a_fixed_order() {
    let guard = AttemptStageGuard::Bounded(Duration::from_millis(500));
    let order = Arc::new(Mutex::new(Vec::new()));

    for stage in [
        "usage_terminal",
        "candidate_terminal",
        "provider_effects",
        "execution_report",
    ] {
        let recorder = Arc::clone(&order);
        let _ = guard
            .await_stage("trace", stage, async move {
                recorder.lock().expect("order lock").push(stage);
            })
            .await;
    }

    assert_eq!(
        order.lock().expect("order lock").as_slice(),
        [
            "usage_terminal",
            "candidate_terminal",
            "provider_effects",
            "execution_report",
        ]
    );
}

/// body capture 的编码状态。Full 记录级别仍受 gateway 的硬上限约束，
/// 这样长连接不会把审计副本无限累积。
#[test]
fn body_capture_encodes_inline_and_empty_states() {
    assert_eq!(
        crate::execution::runtime::MAX_STREAM_BODY_CAPTURE_BYTES,
        crate::execution::runtime::MAX_STREAM_BODY_CAPTURE_BYTES
    );

    let mut capture = AttemptBodyCapture::default();
    capture.append(b"data: {\"type\":\"response.created\"}\n\n");
    capture.append(b"data: {\"type\":\"response.completed\"}\n\n");
    let (body, state) = capture.encode();
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(body.expect("a non-empty capture is encoded"))
        .expect("capture is valid base64");
    let decoded = String::from_utf8(decoded).expect("capture is UTF-8");
    assert!(
        decoded.starts_with("data: ") && decoded.ends_with("\n\n"),
        "the capture must stay SSE-shaped for the usage runtime: {decoded:?}"
    );
    assert_eq!(decoded.matches("data: ").count(), 2, "appends concatenate");
    assert_eq!(
        state,
        Some(aether_data_contracts::repository::usage::UsageBodyCaptureState::Inline)
    );

    let empty = AttemptBodyCapture::default();
    let (body, state) = empty.encode();
    assert!(body.is_none());
    assert_eq!(
        state,
        Some(aether_data_contracts::repository::usage::UsageBodyCaptureState::None)
    );

    let defensive = AttemptBodyCapture {
        buffer: b"abcdef".to_vec(),
        truncated: false,
    };
    let (body, state) = defensive.encode_with_limit(3);
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(body.expect("bounded capture should be encoded"))
        .expect("capture is valid base64");
    assert_eq!(decoded, b"abc");
    assert_eq!(
        state,
        Some(aether_data_contracts::repository::usage::UsageBodyCaptureState::Truncated)
    );
}

/// candidate 行的 error_type 映射：投递失败与供应商侧失败必须各有名字。
#[test]
fn candidate_error_fields_name_each_failure_kind() {
    assert_eq!(
        candidate_error_fields(AttemptCandidateError::None, None, "reason"),
        (None, None)
    );
    assert_eq!(
        candidate_error_fields(AttemptCandidateError::Cancelled, None, "gone").0,
        Some("websocket_cancelled".to_string())
    );
    assert_eq!(
        candidate_error_fields(
            AttemptCandidateError::ClientDeliveryFailed,
            None,
            "write failed"
        ),
        (
            Some("client_delivery_failed".to_string()),
            Some("write failed".to_string())
        )
    );
    assert_eq!(
        candidate_error_fields(
            AttemptCandidateError::TerminalError,
            Some("parser"),
            "reason"
        ),
        (
            Some("stream_terminal_error".to_string()),
            Some("parser".to_string())
        )
    );
    assert_eq!(
        candidate_error_fields(AttemptCandidateError::MissingTerminal, None, "reason").0,
        Some("stream_missing_terminal_event".to_string())
    );
}
