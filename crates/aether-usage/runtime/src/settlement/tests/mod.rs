mod reconciliation_reuse;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use super::{reconcile_usage_policy_cost_for_event, settle_usage_if_needed, UsageSettlementWriter};
use aether_data_contracts::repository::settlement::{
    ReconcileUsagePolicyCostInput, StoredUsagePolicyCostReservation,
    UsagePolicyCostReservationState, UsageSettlementInput,
};
use aether_data_contracts::repository::usage::StoredRequestUsageAudit;
use async_trait::async_trait;
use serde_json::json;

use crate::{UsageEvent, UsageEventData, UsageEventType};

#[derive(Default)]
struct TestSettlementWriter {
    has_writer: bool,
    inputs: Mutex<Vec<UsageSettlementInput>>,
    reconciliations: Mutex<Vec<ReconcileUsagePolicyCostInput>>,
}

#[derive(Default)]
struct SlowSettlementWriter {
    active: AtomicUsize,
    max_active: AtomicUsize,
    inputs: Mutex<Vec<UsageSettlementInput>>,
}

#[async_trait]
impl UsageSettlementWriter for TestSettlementWriter {
    fn has_usage_settlement_writer(&self) -> bool {
        self.has_writer
    }

    async fn reconcile_usage_policy_cost(
        &self,
        input: ReconcileUsagePolicyCostInput,
    ) -> Result<Option<StoredUsagePolicyCostReservation>, aether_data_contracts::DataLayerError>
    {
        self.reconciliations
            .lock()
            .expect("reconciliation inputs lock")
            .push(input);
        Ok(None)
    }

    async fn settle_usage(
        &self,
        input: UsageSettlementInput,
    ) -> Result<
        Option<aether_data_contracts::repository::settlement::StoredUsageSettlement>,
        aether_data_contracts::DataLayerError,
    > {
        self.inputs
            .lock()
            .expect("settlement inputs lock")
            .push(input);
        Ok(None)
    }
}

#[async_trait]
impl UsageSettlementWriter for SlowSettlementWriter {
    fn has_usage_settlement_writer(&self) -> bool {
        true
    }

    async fn settle_usage(
        &self,
        input: UsageSettlementInput,
    ) -> Result<
        Option<aether_data_contracts::repository::settlement::StoredUsageSettlement>,
        aether_data_contracts::DataLayerError,
    > {
        let active = self.active.fetch_add(1, Ordering::AcqRel) + 1;
        self.max_active.fetch_max(active, Ordering::AcqRel);
        tokio::time::sleep(Duration::from_millis(30)).await;
        self.inputs
            .lock()
            .expect("settlement inputs lock")
            .push(input);
        self.active.fetch_sub(1, Ordering::AcqRel);
        Ok(None)
    }
}

fn sample_usage() -> StoredRequestUsageAudit {
    let mut usage = StoredRequestUsageAudit::new(
        "usage-1".to_string(),
        "req-1".to_string(),
        Some("user-1".to_string()),
        Some("key-1".to_string()),
        None,
        None,
        "openai".to_string(),
        "gpt-5".to_string(),
        None,
        Some("provider-1".to_string()),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        false,
        false,
        0,
        0,
        0,
        1.25,
        0.75,
        Some(200),
        None,
        None,
        None,
        None,
        "completed".to_string(),
        "pending".to_string(),
        100,
        200,
        None,
    )
    .expect("usage should build");
    usage.request_metadata = Some(json!({
        "plan_usage_reservation_token": "token-1"
    }));
    usage
}

#[tokio::test]
async fn settles_pending_terminal_usage() {
    let writer = TestSettlementWriter {
        has_writer: true,
        ..Default::default()
    };
    let usage = sample_usage();

    settle_usage_if_needed(&writer, &usage)
        .await
        .expect("settlement should succeed");

    let inputs = writer.inputs.lock().expect("settlement inputs lock");
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0].request_id, "req-1");
    assert_eq!(inputs[0].status, "completed");
    assert_eq!(inputs[0].billing_status, "pending");
    assert_eq!(inputs[0].finalized_at_unix_secs, Some(200));
    assert_eq!(inputs[0].total_cost_usd, 1.25);
    assert_eq!(inputs[0].actual_total_cost_usd, 0.75);
    assert!(!inputs[0].api_key_is_standalone);
    drop(inputs);
    let reconciliations = writer
        .reconciliations
        .lock()
        .expect("reconciliation inputs lock");
    assert_eq!(reconciliations.len(), 1);
    assert_eq!(reconciliations[0].actual_cost_units, 75_000_000);
    assert_eq!(reconciliations[0].reservation_token, "token-1");
    assert_eq!(
        reconciliations[0].terminal_state,
        UsagePolicyCostReservationState::Finalized
    );
}

#[tokio::test]
async fn composite_billing_rate_charges_customer_without_changing_provider_cost() {
    for (group_rate, user_rate, expected_cost) in [(2.0, 0.75, 1.875), (0.0, 3.0, 0.0)] {
        let writer = TestSettlementWriter {
            has_writer: true,
            ..Default::default()
        };
        let mut usage = sample_usage();
        let snapshot =
            aether_data_contracts::repository::usage::BillingMultiplierSnapshot::from_factors(
                std::collections::BTreeMap::from([
                    ("routing_group".to_string(), group_rate),
                    ("user_group".to_string(), user_rate),
                ]),
            )
            .unwrap();
        usage.request_metadata.as_mut().unwrap()["billing_multiplier_snapshot"] = json!(snapshot);
        settle_usage_if_needed(&writer, &usage).await.unwrap();
        let inputs = writer.inputs.lock().unwrap();
        assert_eq!(inputs[0].billing_cost_usd, Some(expected_cost));
        assert_eq!(inputs[0].total_cost_usd, 1.25);
        assert_eq!(inputs[0].actual_total_cost_usd, 0.75);
        assert_eq!(
            writer.reconciliations.lock().unwrap()[0].actual_cost_units,
            (expected_cost * 100_000_000.0).round() as u64
        );
    }
}

#[tokio::test]
async fn corrupt_or_overflowing_billing_rate_never_changes_wallet_or_reservation() {
    for (base, snapshot) in [
        (1.25, serde_json::Value::Null),
        (
            1.25,
            json!({"version":1,"factors":{"routing_group":2},"multiplier":1}),
        ),
        (
            f64::MAX,
            json!({"version":1,"factors":{"routing_group":2},"multiplier":2}),
        ),
    ] {
        let writer = TestSettlementWriter {
            has_writer: true,
            ..Default::default()
        };
        let mut usage = sample_usage();
        usage.total_cost_usd = base;
        usage.request_metadata.as_mut().unwrap()["billing_multiplier_snapshot"] = snapshot;
        assert!(settle_usage_if_needed(&writer, &usage).await.is_err());
        assert!(writer.inputs.lock().unwrap().is_empty());
        assert!(writer.reconciliations.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn releases_pending_cancelled_usage_without_wallet_settlement() {
    let writer = TestSettlementWriter {
        has_writer: true,
        ..Default::default()
    };
    let mut usage = sample_usage();
    usage.status = "cancelled".to_string();
    usage.status_code = Some(499);

    settle_usage_if_needed(&writer, &usage)
        .await
        .expect("skipped settlement should succeed");

    let inputs = writer.inputs.lock().expect("settlement inputs lock");
    assert!(inputs.is_empty());
    drop(inputs);
    let reconciliations = writer
        .reconciliations
        .lock()
        .expect("reconciliation inputs lock");
    assert_eq!(reconciliations.len(), 1);
    assert_eq!(reconciliations[0].actual_cost_units, 0);
    assert_eq!(
        reconciliations[0].terminal_state,
        UsagePolicyCostReservationState::Released
    );
}

#[tokio::test]
async fn cancelled_request_fee_settles_wallet_and_finalizes_cost_reservation() {
    let writer = TestSettlementWriter {
        has_writer: true,
        ..Default::default()
    };
    let mut usage = sample_usage();
    usage.status = "cancelled".to_string();
    usage.status_code = Some(499);
    usage.request_metadata.as_mut().unwrap()["cancelled_request_fee"] = json!(true);
    settle_usage_if_needed(&writer, &usage).await.unwrap();
    let inputs = writer.inputs.lock().unwrap();
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0].status, "cancelled");
    assert_eq!(inputs[0].actual_total_cost_usd, usage.actual_total_cost_usd);
    let reconciliations = writer.reconciliations.lock().unwrap();
    assert_eq!(reconciliations.len(), 1);
    assert_eq!(
        reconciliations[0].terminal_state,
        UsagePolicyCostReservationState::Finalized
    );
    assert_eq!(reconciliations[0].actual_cost_units, 75_000_000);
}

#[tokio::test]
async fn cancelled_request_fee_event_finalizes_cost_reservation() {
    let writer = TestSettlementWriter {
        has_writer: true,
        ..Default::default()
    };
    let event = UsageEvent::new(
        UsageEventType::Cancelled,
        "req-cancelled-fee",
        UsageEventData {
            user_id: Some("user-1".to_string()),
            actual_total_cost_usd: Some(0.01),
            request_metadata: Some(json!({
                "cancelled_request_fee": true,
                "plan_usage_reservation_token": "server-token"
            })),
            ..Default::default()
        },
    );
    reconcile_usage_policy_cost_for_event(&writer, &event)
        .await
        .unwrap();
    let reconciliations = writer.reconciliations.lock().unwrap();
    assert_eq!(reconciliations.len(), 1);
    assert_eq!(
        reconciliations[0].terminal_state,
        UsagePolicyCostReservationState::Finalized
    );
    assert_eq!(reconciliations[0].actual_cost_units, 1_000_000);
}

#[tokio::test]
async fn releases_failed_usage_before_void_settlement() {
    let writer = TestSettlementWriter {
        has_writer: true,
        ..Default::default()
    };
    let mut usage = sample_usage();
    usage.status = "failed".to_string();

    settle_usage_if_needed(&writer, &usage)
        .await
        .expect("failed usage should settle");

    assert_eq!(
        writer.inputs.lock().expect("settlement inputs lock").len(),
        1
    );
    let reconciliations = writer
        .reconciliations
        .lock()
        .expect("reconciliation inputs lock");
    assert_eq!(
        reconciliations[0].terminal_state,
        UsagePolicyCostReservationState::Released
    );
    assert_eq!(reconciliations[0].actual_cost_units, 0);
}

#[tokio::test]
async fn skips_cost_reconciliation_for_legacy_usage_without_token() {
    let writer = TestSettlementWriter {
        has_writer: true,
        ..Default::default()
    };
    let mut usage = sample_usage();
    usage.request_metadata = None;

    settle_usage_if_needed(&writer, &usage)
        .await
        .expect("legacy usage should still settle its wallet charge");

    assert_eq!(
        writer
            .reconciliations
            .lock()
            .expect("reconciliation lock")
            .len(),
        0
    );
    assert_eq!(
        writer.inputs.lock().expect("settlement inputs lock").len(),
        1
    );
}

#[tokio::test]
async fn ignores_blank_reservation_token_metadata() {
    let writer = TestSettlementWriter {
        has_writer: true,
        ..Default::default()
    };
    let mut usage = sample_usage();
    usage.request_metadata = Some(json!({
        "plan_usage_reservation_token": "  "
    }));

    settle_usage_if_needed(&writer, &usage)
        .await
        .expect("blank token should be treated as legacy usage");

    assert!(writer
        .reconciliations
        .lock()
        .expect("reconciliation lock")
        .is_empty());
    assert_eq!(
        writer.inputs.lock().expect("settlement inputs lock").len(),
        1
    );
}

#[tokio::test]
async fn event_reconciliation_requires_enriched_cost_and_preserves_server_token() {
    let writer = TestSettlementWriter {
        has_writer: true,
        ..Default::default()
    };
    let mut event = UsageEvent::new(
        UsageEventType::Completed,
        "shared-trace",
        UsageEventData {
            user_id: Some("user-1".to_string()),
            provider_name: "openai".to_string(),
            model: "gpt-5".to_string(),
            request_metadata: Some(json!({
                "plan_usage_reservation_token": "server-token"
            })),
            ..UsageEventData::default()
        },
    );
    assert!(matches!(
        reconcile_usage_policy_cost_for_event(&writer, &event).await,
        Err(aether_data_contracts::DataLayerError::InvalidInput(_))
    ));
    assert!(writer
        .reconciliations
        .lock()
        .expect("reconciliations lock")
        .is_empty());

    event.data.actual_total_cost_usd = Some(1.25);
    reconcile_usage_policy_cost_for_event(&writer, &event)
        .await
        .expect("enriched terminal event should reconcile");
    let reconciliations = writer.reconciliations.lock().expect("reconciliations lock");
    assert_eq!(reconciliations.len(), 1);
    assert_eq!(reconciliations[0].request_id, "shared-trace");
    assert_eq!(reconciliations[0].reservation_token, "server-token");
    assert_eq!(reconciliations[0].actual_cost_units, 125_000_000);
}

#[tokio::test]
async fn deferred_event_keeps_cost_reservation_without_requiring_actual_cost() {
    let writer = TestSettlementWriter {
        has_writer: true,
        ..Default::default()
    };
    let event = UsageEvent::new(
        UsageEventType::Completed,
        "possibly-sent-request",
        UsageEventData {
            user_id: Some("user-1".to_string()),
            provider_name: "openai".to_string(),
            model: "gpt-5".to_string(),
            request_metadata: Some(json!({
                "plan_usage_reservation_token": "server-token",
                "plan_usage_reservation_deferred": true
            })),
            ..UsageEventData::default()
        },
    );

    reconcile_usage_policy_cost_for_event(&writer, &event)
        .await
        .expect("deferred reconciliation should not require unknown actual cost");

    assert!(writer
        .reconciliations
        .lock()
        .expect("reconciliations lock")
        .is_empty());
}

#[tokio::test]
async fn deferred_stored_usage_skips_cost_reconcile_but_still_settles_wallet() {
    let writer = TestSettlementWriter {
        has_writer: true,
        ..Default::default()
    };
    let mut usage = sample_usage();
    usage.request_metadata = Some(json!({
        "plan_usage_reservation_token": "server-token",
        "plan_usage_reservation_deferred": true
    }));

    settle_usage_if_needed(&writer, &usage)
        .await
        .expect("wallet settlement should continue");

    assert!(writer
        .reconciliations
        .lock()
        .expect("reconciliations lock")
        .is_empty());
    assert_eq!(
        writer.inputs.lock().expect("settlement inputs lock").len(),
        1
    );
}

#[test]
fn deferred_metadata_requires_a_boolean_true() {
    assert!(super::plan_usage_reservation_reconciliation_is_deferred(
        Some(&json!({"plan_usage_reservation_deferred": true}))
    ));
    assert!(!super::plan_usage_reservation_reconciliation_is_deferred(
        Some(&json!({"plan_usage_reservation_deferred": "true"}))
    ));
}

#[tokio::test]
async fn propagates_standalone_key_flag_from_usage_metadata() {
    let writer = TestSettlementWriter {
        has_writer: true,
        ..Default::default()
    };
    let mut usage = sample_usage();
    usage.request_metadata = Some(json!({ "api_key_is_standalone": true }));

    settle_usage_if_needed(&writer, &usage)
        .await
        .expect("settlement should succeed");

    let inputs = writer.inputs.lock().expect("settlement inputs lock");
    assert_eq!(inputs.len(), 1);
    assert!(inputs[0].api_key_is_standalone);
}

#[tokio::test]
async fn skips_when_usage_is_not_pending_or_terminal() {
    let writer = TestSettlementWriter {
        has_writer: true,
        ..Default::default()
    };
    let mut usage = sample_usage();
    usage.billing_status = "settled".to_string();
    usage.status = "streaming".to_string();

    settle_usage_if_needed(&writer, &usage)
        .await
        .expect("skipped settlement should succeed");

    let inputs = writer.inputs.lock().expect("settlement inputs lock");
    assert!(inputs.is_empty());
}

#[tokio::test]
async fn rejects_non_finite_costs_before_writing() {
    let writer = TestSettlementWriter {
        has_writer: true,
        ..Default::default()
    };
    let mut usage = sample_usage();
    usage.total_cost_usd = f64::NAN;

    let err = settle_usage_if_needed(&writer, &usage)
        .await
        .expect_err("non-finite costs should be rejected");

    assert!(matches!(
        err,
        aether_data_contracts::DataLayerError::InvalidInput(_)
    ));
    let inputs = writer.inputs.lock().expect("settlement inputs lock");
    assert!(inputs.is_empty());
}

#[tokio::test]
async fn serializes_settlements_for_same_billing_subject() {
    let writer = SlowSettlementWriter::default();
    let mut first = sample_usage();
    first.request_id = "req-same-subject-1".to_string();
    let mut second = sample_usage();
    second.request_id = "req-same-subject-2".to_string();

    tokio::try_join!(
        settle_usage_if_needed(&writer, &first),
        settle_usage_if_needed(&writer, &second)
    )
    .expect("settlements should succeed");

    assert_eq!(writer.max_active.load(Ordering::Acquire), 1);
    assert_eq!(writer.inputs.lock().expect("inputs lock").len(), 2);
}
