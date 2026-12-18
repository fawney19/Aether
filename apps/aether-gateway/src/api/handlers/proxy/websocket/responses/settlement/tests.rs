use super::super::turn::ResponsesWebSocketTurnOutcome;
use super::{attempt_facts_for_outcome, settle_signal_for_client_delivery_failure};
use crate::execution::runtime::attempt_lifecycle::{
    AttemptClientDelivery, AttemptProviderOutcome, AttemptTerminalFacts,
};

const fn terminal(status_code: u16) -> AttemptProviderOutcome {
    AttemptProviderOutcome::Terminal {
        status_code,
        cancelled_by_provider: false,
    }
}

const fn provider_cancelled() -> AttemptProviderOutcome {
    AttemptProviderOutcome::Terminal {
        status_code: 499,
        cancelled_by_provider: true,
    }
}

const fn aborted(status_code: u16, reason: &'static str) -> AttemptProviderOutcome {
    AttemptProviderOutcome::Aborted {
        status_code,
        reason,
        stream_timeout: status_code == 504,
    }
}

/// §1.6 现状 outcome → 双事实映射表，逐行。
#[test]
fn every_settle_signal_maps_to_a_provider_outcome_and_a_client_delivery() {
    assert_eq!(
        attempt_facts_for_outcome(
            None,
            AttemptClientDelivery::Complete,
            ResponsesWebSocketTurnOutcome::ProviderTerminal {
                status_code: 200,
                cancelled: false,
            },
        ),
        AttemptTerminalFacts {
            provider: terminal(200),
            delivery: AttemptClientDelivery::Complete,
        }
    );
    assert_eq!(
        attempt_facts_for_outcome(
            None,
            AttemptClientDelivery::Complete,
            ResponsesWebSocketTurnOutcome::ProviderTerminal {
                status_code: 499,
                cancelled: true,
            },
        ),
        AttemptTerminalFacts {
            provider: provider_cancelled(),
            delivery: AttemptClientDelivery::Complete,
        }
    );
    assert_eq!(
        attempt_facts_for_outcome(
            None,
            AttemptClientDelivery::Complete,
            ResponsesWebSocketTurnOutcome::upstream_closed()
        ),
        AttemptTerminalFacts {
            provider: aborted(
                502,
                "upstream WebSocket closed before provider terminal event"
            ),
            delivery: AttemptClientDelivery::Complete,
        }
    );
    assert_eq!(
        attempt_facts_for_outcome(
            None,
            AttemptClientDelivery::Complete,
            ResponsesWebSocketTurnOutcome::client_disconnected()
        ),
        AttemptTerminalFacts {
            provider: aborted(499, "client disconnected before provider terminal event"),
            delivery: AttemptClientDelivery::Aborted {
                reason: "client disconnected before provider terminal event",
            },
        }
    );

    // 超时一族必须保留 stream_timeout 标记，否则 pool stream timeout 效果丢失。
    let first_event_timeout = attempt_facts_for_outcome(
        None,
        AttemptClientDelivery::Complete,
        ResponsesWebSocketTurnOutcome::first_event_timeout(),
    );
    assert!(first_event_timeout.provider.stream_timeout());
    let terminal_timeout = attempt_facts_for_outcome(
        None,
        AttemptClientDelivery::Complete,
        ResponsesWebSocketTurnOutcome::terminal_timeout(),
    );
    assert!(terminal_timeout.provider.stream_timeout());
    // 非 504 的失败不得被当成流式超时。
    assert!(!attempt_facts_for_outcome(
        None,
        AttemptClientDelivery::Complete,
        ResponsesWebSocketTurnOutcome::upstream_closed()
    )
    .provider
    .stream_timeout());
    // provider 终态即使状态码是 504 也不投射 stream timeout：现状
    // `stream_timeout()` 只匹配 Failure 分支。
    assert!(!attempt_facts_for_outcome(
        None,
        AttemptClientDelivery::Complete,
        ResponsesWebSocketTurnOutcome::ProviderTerminal {
            status_code: 504,
            cancelled: false,
        },
    )
    .provider
    .stream_timeout());
}

/// `Cancelled` 不携带 provider 信息，已观察到的终态不能被它覆盖；
/// `ProviderTerminal` / `Failure` 本身就是权威的 provider 事实。
#[test]
fn an_observed_provider_terminal_survives_a_client_side_cancellation() {
    let observed = terminal(200);

    let facts = attempt_facts_for_outcome(
        Some(observed),
        AttemptClientDelivery::Complete,
        ResponsesWebSocketTurnOutcome::client_disconnected(),
    );
    assert_eq!(facts.provider, observed);
    assert_eq!(
        facts.delivery,
        AttemptClientDelivery::Aborted {
            reason: "client disconnected before provider terminal event",
        }
    );

    // 权威信号不被已记录事实改写。
    let facts = attempt_facts_for_outcome(
        Some(observed),
        AttemptClientDelivery::Complete,
        ResponsesWebSocketTurnOutcome::upstream_closed(),
    );
    assert_eq!(
        facts.provider,
        aborted(
            502,
            "upstream WebSocket closed before provider terminal event"
        )
    );
    assert_eq!(facts.delivery, AttemptClientDelivery::Complete);
}

/// 结算信号的选择：provider 终态已到达就用它，否则才是 client 断开。
/// 这是修正的核心——旧实现无条件用 client_disconnected() 覆盖，
/// 于是已完成的响应被记成 void billing。
#[test]
fn a_reached_terminal_is_the_settle_signal_for_a_delivery_failure() {
    let terminal_outcome = ResponsesWebSocketTurnOutcome::ProviderTerminal {
        status_code: 200,
        cancelled: false,
    };
    assert_eq!(
        settle_signal_for_client_delivery_failure(Some(terminal_outcome)),
        terminal_outcome
    );
    assert_eq!(
        settle_signal_for_client_delivery_failure(None),
        ResponsesWebSocketTurnOutcome::client_disconnected()
    );
}

/// 明确记录的投递失败不会被结算信号推出的「投递成功」覆盖。
#[test]
fn a_recorded_delivery_failure_survives_a_provider_terminal_settle_signal() {
    let facts = attempt_facts_for_outcome(
        Some(terminal(200)),
        AttemptClientDelivery::Aborted {
            reason: "write failed",
        },
        ResponsesWebSocketTurnOutcome::ProviderTerminal {
            status_code: 200,
            cancelled: false,
        },
    );
    assert_eq!(facts.provider, terminal(200));
    assert_eq!(
        facts.delivery,
        AttemptClientDelivery::Aborted {
            reason: "write failed"
        }
    );
    // 投递失败不是供应商的错误，摘要不该因此补 parser_error。
    assert_eq!(facts.forced_error(), None);
}

#[test]
fn plan_permit_loss_is_gateway_cancellation_not_provider_failure() {
    let facts = attempt_facts_for_outcome(
        None,
        AttemptClientDelivery::Complete,
        ResponsesWebSocketTurnOutcome::connection_admission_lost(),
    );

    assert_eq!(
        facts.provider,
        aborted(
            499,
            "gateway WebSocket connection admission became unhealthy"
        )
    );
    assert_eq!(
        facts.delivery,
        AttemptClientDelivery::Aborted {
            reason: "gateway WebSocket connection admission became unhealthy"
        }
    );
    assert_eq!(facts.forced_error(), None);
}
