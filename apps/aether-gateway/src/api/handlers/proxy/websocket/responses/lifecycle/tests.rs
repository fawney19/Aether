use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::{
    await_owned_turn_begin, await_owned_turn_begin_with_timeout, await_turn_finalization_handle,
    responses_websocket_turn_start_close, responses_websocket_turn_start_http_status,
    spawn_bounded_adapter_observation_with_timeout,
};
use crate::admission::plan::PlanUsagePolicyRejection;
use crate::GatewayError;

#[test]
fn admission_timeout_uses_http_429_and_keeps_the_retry_later_close_code() {
    let error = GatewayError::AdmissionTimeout {
        trace_id: "turn-admission".to_string(),
        gate: "gateway_upstream_execution",
        queue_budget_ms: 25,
    };

    assert_eq!(responses_websocket_turn_start_http_status(&error), 429);
    assert_eq!(
        responses_websocket_turn_start_close(&error),
        (1013, "gateway_busy")
    );
}

#[test]
fn plan_usage_limit_uses_http_429_and_retry_later_close_code() {
    let error = GatewayError::PlanUsageLimited(PlanUsagePolicyRejection {
        metric: "actual_cost_usd",
        limit: 10.0,
        retry_after: 60,
        window: "calendar_month",
    });

    assert_eq!(responses_websocket_turn_start_http_status(&error), 429);
    assert_eq!(
        responses_websocket_turn_start_close(&error),
        (1013, "plan_usage_limit_exceeded")
    );
}

/// C6 依赖的性质：结算是「等到落地」而不是「排进队列」。
///
/// 透明重试在这之后立刻按 health / adaptive / pool 状态规划下一个 attempt，
/// 所以结算任务必须已经跑完——只把 handle 挂起来是不够的。
#[tokio::test]
async fn awaiting_a_finalization_handle_runs_the_settlement_to_completion() {
    let settled = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&settled);
    let handle = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(60)).await;
        flag.store(true, Ordering::SeqCst);
    });

    assert!(
        !settled.load(Ordering::SeqCst),
        "the settlement has not finished yet"
    );
    await_turn_finalization_handle(handle).await;
    assert!(
        settled.load(Ordering::SeqCst),
        "the settlement must be complete before the caller proceeds"
    );
}

/// 顺序型：结算的每一步都要排在规划之前。
///
/// 用计数器替身重放透明重试的两步——旧 attempt 结算完成写入 1，规划开始时
/// 读到的必须已经是 1。旧实现在这里先规划、再把结算排进队列，规划读到的是 0。
#[tokio::test]
async fn transparent_retry_replans_only_after_the_previous_attempt_is_settled() {
    let steps = Arc::new(AtomicUsize::new(0));

    // 第一步：结算旧 attempt（等到落地）。
    let recorder = Arc::clone(&steps);
    let settlement = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(40)).await;
        recorder.store(1, Ordering::SeqCst);
    });
    await_turn_finalization_handle(settlement).await;

    // 第二步：规划下一个 attempt，它读到的状态必须是结算之后的。
    let observed_at_planning = steps.load(Ordering::SeqCst);
    assert_eq!(
        observed_at_planning, 1,
        "planning must observe the state projected by the settled attempt"
    );
}

/// 结算任务失败（panic / cancel）也必须让调用方继续，不能把 relay loop 卡死。
#[tokio::test]
async fn a_failed_finalization_task_still_releases_the_caller() {
    let handle = tokio::spawn(async { panic!("settlement task exploded") });
    await_turn_finalization_handle(handle).await;
}

#[tokio::test]
async fn cancelling_the_caller_does_not_cancel_turn_begin_or_drop_an_unowned_result() {
    struct DropProbe(Arc<AtomicBool>);
    impl Drop for DropProbe {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let begin_finished = Arc::new(AtomicBool::new(false));
    let result_dropped = Arc::new(AtomicBool::new(false));
    let finished = Arc::clone(&begin_finished);
    let dropped = Arc::clone(&result_dropped);
    let caller = tokio::spawn(async move {
        await_owned_turn_begin(
            async move {
                tokio::time::sleep(Duration::from_millis(60)).await;
                finished.store(true, Ordering::SeqCst);
                Ok(DropProbe(dropped))
            },
            Duration::from_secs(1),
            "turn-begin-cancel".to_string(),
        )
        .await
    });

    tokio::time::sleep(Duration::from_millis(10)).await;
    caller.abort();
    let _ = caller.await;
    tokio::time::sleep(Duration::from_millis(120)).await;

    assert!(
        begin_finished.load(Ordering::SeqCst),
        "the owned begin task must outlive its cancelled relay caller"
    );
    assert!(
        result_dropped.load(Ordering::SeqCst),
        "an undeliverable armed result must be dropped so its cleanup guard runs"
    );
}

#[tokio::test]
async fn turn_begin_owner_deadline_drops_stalled_work_and_its_guards() {
    struct DropProbe(Arc<AtomicBool>);
    impl Drop for DropProbe {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let dropped = Arc::new(AtomicBool::new(false));
    let task_dropped = Arc::clone(&dropped);
    let result: Result<(), GatewayError> = await_owned_turn_begin_with_timeout(
        async move {
            let _probe = DropProbe(task_dropped);
            std::future::pending::<()>().await;
            Ok(())
        },
        Duration::from_millis(20),
        "turn-begin-deadline".to_string(),
    )
    .await;

    assert!(matches!(
        result,
        Err(GatewayError::LocalExecutionPlanningTimeout {
            trace_id,
            phase: "responses_websocket_turn_begin_owner",
            timeout_ms: 20,
        }) if trace_id == "turn-begin-deadline"
    ));
    assert!(
        dropped.load(Ordering::SeqCst),
        "owner timeout must drop the stalled begin future so RAII cleanup runs"
    );
}

#[tokio::test]
async fn cancelling_observation_waiter_cannot_bypass_the_owner_timeout() {
    struct DropProbe(Arc<AtomicBool>);
    impl Drop for DropProbe {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let dropped = Arc::new(AtomicBool::new(false));
    let task_dropped = Arc::clone(&dropped);
    let observation = async move {
        let _probe = DropProbe(task_dropped);
        std::future::pending::<()>().await;
    };
    let owner =
        spawn_bounded_adapter_observation_with_timeout(observation, Duration::from_millis(20));
    let waiter = tokio::spawn(async move {
        let _ = owner.await;
    });
    waiter.abort();
    let _ = waiter.await;

    tokio::time::timeout(Duration::from_secs(1), async {
        while !dropped.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("detached observation owner must enforce its own timeout");
}
