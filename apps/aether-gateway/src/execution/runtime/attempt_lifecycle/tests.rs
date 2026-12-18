use super::{
    classify_attempt_provider_effect, classify_attempt_settlement, AttemptBilling,
    AttemptCandidateError, AttemptCandidateStatus, AttemptClientDelivery, AttemptProviderEffect,
    AttemptProviderOutcome, AttemptSettlement, AttemptSettlementInputs, AttemptTerminalFacts,
};

fn settle(
    provider: AttemptProviderOutcome,
    delivery: AttemptClientDelivery,
    report_represents_failure: bool,
    observed_finish: bool,
    has_parser_error: bool,
) -> AttemptSettlement {
    classify_attempt_settlement(AttemptSettlementInputs {
        facts: AttemptTerminalFacts { provider, delivery },
        report_represents_failure,
        observed_finish,
        has_parser_error,
    })
}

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

/// 投递失败时 `forced_error` 必须为 `None`：客户端走了不是供应商的错误。
/// 与现状 `ResponsesWebSocketTurnOutcome::forced_error()` 对 `Cancelled`
/// 返回 `None` 一致。
#[test]
fn only_a_provider_abort_with_complete_delivery_is_a_forced_error() {
    assert_eq!(
        AttemptTerminalFacts {
            provider: aborted(502, "upstream failed"),
            delivery: AttemptClientDelivery::Complete,
        }
        .forced_error(),
        Some("upstream failed")
    );
    assert_eq!(
        AttemptTerminalFacts {
            provider: aborted(499, "client went away"),
            delivery: AttemptClientDelivery::Aborted {
                reason: "client went away"
            },
        }
        .forced_error(),
        None
    );
    assert_eq!(
        AttemptTerminalFacts {
            provider: terminal(200),
            delivery: AttemptClientDelivery::Complete,
        }
        .forced_error(),
        None
    );
}

#[test]
fn the_recorded_reason_prefers_the_client_delivery_failure() {
    assert_eq!(
        AttemptTerminalFacts {
            provider: terminal(200),
            delivery: AttemptClientDelivery::Aborted {
                reason: "client went away"
            },
        }
        .reason(),
        "client went away"
    );
    assert_eq!(
        AttemptTerminalFacts {
            provider: provider_cancelled(),
            delivery: AttemptClientDelivery::Complete,
        }
        .reason(),
        "provider cancelled the response"
    );
    assert_eq!(
        AttemptTerminalFacts {
            provider: terminal(200),
            delivery: AttemptClientDelivery::Complete,
        }
        .reason(),
        "provider returned a terminal response event"
    );
    assert_eq!(
        AttemptTerminalFacts {
            provider: aborted(502, "upstream failed"),
            delivery: AttemptClientDelivery::Complete,
        }
        .reason(),
        "upstream failed"
    );
}

/// §1.6 结算表，逐行。
#[test]
fn settlement_table_row_provider_cancelled_is_void_regardless_of_delivery() {
    for delivery in [
        AttemptClientDelivery::Complete,
        AttemptClientDelivery::Aborted { reason: "gone" },
    ] {
        for report_represents_failure in [false, true] {
            let settlement = settle(
                provider_cancelled(),
                delivery,
                report_represents_failure,
                true,
                false,
            );
            assert_eq!(
                settlement,
                AttemptSettlement {
                    status_code: 499,
                    billing: AttemptBilling::Void,
                    candidate_status: AttemptCandidateStatus::Cancelled,
                    candidate_error: AttemptCandidateError::Cancelled,
                    provider_effect: AttemptProviderEffect::ReleasePoolKeyLease,
                    submit_execution_report: false,
                },
                "delivery={delivery:?} report_failure={report_represents_failure}"
            );
        }
    }
}

#[test]
fn settlement_table_row_aborted_provider_with_aborted_delivery_is_void() {
    let settlement = settle(
        aborted(499, "client went away"),
        AttemptClientDelivery::Aborted {
            reason: "client went away",
        },
        true,
        false,
        false,
    );
    assert_eq!(
        settlement,
        AttemptSettlement {
            status_code: 499,
            billing: AttemptBilling::Void,
            candidate_status: AttemptCandidateStatus::Cancelled,
            candidate_error: AttemptCandidateError::Cancelled,
            provider_effect: AttemptProviderEffect::ReleasePoolKeyLease,
            submit_execution_report: false,
        }
    );
}

#[test]
fn settlement_table_row_clean_provider_terminal_is_a_billed_success() {
    let settlement = settle(
        terminal(200),
        AttemptClientDelivery::Complete,
        false,
        true,
        false,
    );
    assert_eq!(
        settlement,
        AttemptSettlement {
            status_code: 200,
            billing: AttemptBilling::Billed,
            candidate_status: AttemptCandidateStatus::Success,
            candidate_error: AttemptCandidateError::None,
            provider_effect: AttemptProviderEffect::ProviderSuccess,
            submit_execution_report: true,
        }
    );
}

/// 合法 `response.incomplete`：记账层判失败，但供应商工作正常，
/// 不扣健康分、只释放 lease，并且账单照记。
#[test]
fn settlement_table_row_legitimate_incomplete_is_billed_without_provider_failure() {
    let settlement = settle(
        terminal(200),
        AttemptClientDelivery::Complete,
        true,
        true,
        false,
    );
    assert_eq!(
        settlement,
        AttemptSettlement {
            status_code: 200,
            billing: AttemptBilling::Billed,
            candidate_status: AttemptCandidateStatus::Failed,
            candidate_error: AttemptCandidateError::TerminalError,
            provider_effect: AttemptProviderEffect::ReleasePoolKeyLease,
            submit_execution_report: true,
        }
    );
}

#[test]
fn settlement_table_row_provider_abort_projects_a_provider_failure() {
    let settlement = settle(
        aborted(
            502,
            "upstream WebSocket closed before provider terminal event",
        ),
        AttemptClientDelivery::Complete,
        true,
        false,
        false,
    );
    assert_eq!(
        settlement,
        AttemptSettlement {
            status_code: 502,
            billing: AttemptBilling::Billed,
            candidate_status: AttemptCandidateStatus::Failed,
            candidate_error: AttemptCandidateError::MissingTerminal,
            provider_effect: AttemptProviderEffect::ProviderFailure,
            submit_execution_report: true,
        }
    );
}

/// ✱ 修正后的那一行：provider 终态已到达，客户端投递失败不再作废账单。
///
/// 供应商已经完成推理并消耗 token，客户端还能用 `previous_response_id`
/// 续取这条响应；把成本记成 0 等于让上游账单凭空消失。投递失败作为独立
/// 事实留在 candidate 的错误分类里。
#[test]
fn settlement_table_row_client_delivery_failure_keeps_a_reached_terminal_billed() {
    let settlement = settle(
        terminal(200),
        AttemptClientDelivery::Aborted {
            reason: "gateway could not relay the provider event to the client",
        },
        false,
        true,
        false,
    );
    assert_eq!(
        settlement,
        AttemptSettlement {
            status_code: 200,
            billing: AttemptBilling::Billed,
            candidate_status: AttemptCandidateStatus::Success,
            candidate_error: AttemptCandidateError::ClientDeliveryFailed,
            provider_effect: AttemptProviderEffect::ProviderSuccess,
            submit_execution_report: true,
        }
    );

    // 除了 candidate 的错误分类，其余判定与「投递成功」完全一致。
    let delivered = settle(
        terminal(200),
        AttemptClientDelivery::Complete,
        false,
        true,
        false,
    );
    assert_eq!(settlement.status_code, delivered.status_code);
    assert_eq!(settlement.billing, delivered.billing);
    assert_eq!(settlement.candidate_status, delivered.candidate_status);
    assert_eq!(settlement.provider_effect, delivered.provider_effect);
    assert_eq!(
        settlement.submit_execution_report,
        delivered.submit_execution_report
    );
    assert_ne!(settlement.candidate_error, delivered.candidate_error);
}

/// 供应商还没给出终态时，客户端投递失败仍然作废账单：这一轮确实没有产出。
#[test]
fn a_delivery_failure_without_a_provider_terminal_still_voids_the_bill() {
    let settlement = settle(
        aborted(499, "client went away"),
        AttemptClientDelivery::Aborted {
            reason: "client went away",
        },
        false,
        false,
        false,
    );
    assert_eq!(settlement.status_code, 499);
    assert_eq!(settlement.billing, AttemptBilling::Void);
    assert_eq!(
        settlement.candidate_status,
        AttemptCandidateStatus::Cancelled
    );
    assert_eq!(settlement.candidate_error, AttemptCandidateError::Cancelled);
    assert!(!settlement.submit_execution_report);
}

/// 供应商自己声明取消时，即使内容送到了客户端也不计费。
#[test]
fn a_provider_declared_cancellation_is_void_even_when_delivered() {
    let settlement = settle(
        provider_cancelled(),
        AttemptClientDelivery::Complete,
        false,
        true,
        false,
    );
    assert_eq!(settlement.billing, AttemptBilling::Void);
    assert_eq!(settlement.candidate_error, AttemptCandidateError::Cancelled);
}

/// 记账层判 Success，但摘要没观察到 finish：现状会写出
/// 「candidate=Success + error_type=stream_missing_terminal_event」，
/// 所以状态与错误分类必须各自独立。
#[test]
fn a_missing_terminal_can_coexist_with_a_successful_candidate_status() {
    let settlement = settle(
        terminal(200),
        AttemptClientDelivery::Complete,
        false,
        false,
        false,
    );
    assert_eq!(settlement.candidate_status, AttemptCandidateStatus::Success);
    assert_eq!(
        settlement.candidate_error,
        AttemptCandidateError::MissingTerminal
    );
    // missing_terminal 仍然要投射供应商失败。
    assert_eq!(
        settlement.provider_effect,
        AttemptProviderEffect::ProviderFailure
    );
}

#[test]
fn a_parser_error_projects_a_provider_failure_even_on_a_clean_status_code() {
    let settlement = settle(
        terminal(200),
        AttemptClientDelivery::Complete,
        true,
        true,
        true,
    );
    assert_eq!(
        settlement.provider_effect,
        AttemptProviderEffect::ProviderFailure
    );
    assert_eq!(settlement.billing, AttemptBilling::Billed);
}

#[test]
fn a_legitimate_incomplete_still_releases_the_pool_key_lease() {
    // 共享 usage 判定目前仍把 response.incomplete 记成终态失败，于是会出现
    // failed=true 而 projects_provider_failure=false 的组合。这种组合必须
    // 明确落到「只释放 lease」的分支，否则 lease 会挂到 TTL 过期。
    let effect = classify_attempt_provider_effect(false, false, true);

    assert_eq!(effect, AttemptProviderEffect::ReleasePoolKeyLease);
    assert!(effect.releases_pool_key_lease());
}

#[test]
fn every_provider_effect_releases_the_pool_key_lease() {
    for (cancelled, projects_provider_failure, failed, expected) in [
        (
            true,
            false,
            false,
            AttemptProviderEffect::ReleasePoolKeyLease,
        ),
        (true, true, true, AttemptProviderEffect::ReleasePoolKeyLease),
        (false, true, true, AttemptProviderEffect::ProviderFailure),
        (
            false,
            false,
            true,
            AttemptProviderEffect::ReleasePoolKeyLease,
        ),
        (false, false, false, AttemptProviderEffect::ProviderSuccess),
    ] {
        let effect = classify_attempt_provider_effect(cancelled, projects_provider_failure, failed);
        assert_eq!(
                effect, expected,
                "cancelled={cancelled} projects_provider_failure={projects_provider_failure} failed={failed}"
            );
        assert!(
            effect.releases_pool_key_lease(),
            "every effect branch must release the pool key lease"
        );
    }
}

/// 每一个结算分支都必须释放 lease：这条不变量跨越整张结算表。
#[test]
fn every_settlement_branch_releases_the_pool_key_lease() {
    let providers = [
        terminal(200),
        terminal(429),
        provider_cancelled(),
        aborted(502, "upstream failed"),
        aborted(504, "timed out"),
    ];
    let deliveries = [
        AttemptClientDelivery::Complete,
        AttemptClientDelivery::Aborted { reason: "gone" },
    ];
    for provider in providers {
        for delivery in deliveries {
            for report_represents_failure in [false, true] {
                for observed_finish in [false, true] {
                    for has_parser_error in [false, true] {
                        let settlement = settle(
                            provider,
                            delivery,
                            report_represents_failure,
                            observed_finish,
                            has_parser_error,
                        );
                        assert!(
                            settlement.provider_effect.releases_pool_key_lease(),
                            "provider={provider:?} delivery={delivery:?}"
                        );
                        // 作废账单的分支一律不提交 execution report。
                        assert_eq!(
                            settlement.submit_execution_report,
                            !settlement.billing.is_void(),
                            "provider={provider:?} delivery={delivery:?}"
                        );
                    }
                }
            }
        }
    }
}
