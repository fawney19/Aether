use crate::{daily_quota::DailyQuota, PostgresTransaction};
use aether_billing_pricing::Usd;
use aether_wallet::{WalletChange, WalletCoverage};
use async_trait::async_trait;
use sqlx::{PgPool, Row};

mod policy;
#[cfg(test)]
mod tests;
mod wallet;

use aether_data_contracts::repository::settlement::{
    settlement_billable_cost_usd, settlement_billing_status_for_usage_status,
    ReconcileUsagePolicyCostInput, ReleaseUsagePolicyRequestAdmissionInput,
    ReserveUsagePolicyCostInput, ReserveUsagePolicyCostOutcome, ReserveUsagePolicyRequestInput,
    ReserveUsagePolicyRequestOutcome, SettlementWriteRepository, StoredUsagePolicyCostReservation,
    StoredUsagePolicyRequestAdmission, StoredUsageSettlement, UsagePolicyCostReservationState,
    UsagePolicyRequestAdmissionState, UsageSettlementInput,
};
use aether_data_contracts::DataLayerError;

use crate::error::SqlxResultExt;
use crate::PostgresTransactionRunner;

// When this SELECT waits, the updated usage row is visible to FOR UPDATE,
// but the joined receipt may still be stale. Read the full receipt in a fresh
// statement only on the replay path.
const LOCK_USAGE_SQL: &str = r#"
SELECT usage_record.billing_status AS row_status, s.billing_status AS snapshot_status,
       COALESCE(k.is_standalone, false) AS standalone,
       COALESCE((usage_record.request_metadata->'api_key_is_standalone')::jsonb = 'true'::jsonb, false) AS captured_standalone,
       COALESCE((usage_record.request_metadata->'plan_wallet_fallback')::jsonb = 'true'::jsonb, false) AS wallet_only
FROM "usage" AS usage_record
LEFT JOIN usage_settlement_snapshots s ON s.request_id = usage_record.request_id
LEFT JOIN api_keys k ON k.id = $2
WHERE usage_record.request_id = $1
FOR UPDATE OF usage_record
"#;

const FIND_USAGE_FOR_SETTLEMENT_SQL: &str = r#"
SELECT
  usage_record.request_id,
  COALESCE(usage_settlement_snapshots.wallet_id, usage_record.wallet_id) AS wallet_id,
  COALESCE(usage_settlement_snapshots.billing_status, usage_record.billing_status) AS billing_status,
  COALESCE(
    CAST(usage_settlement_snapshots.wallet_balance_before AS DOUBLE PRECISION),
    CAST(usage_record.wallet_balance_before AS DOUBLE PRECISION)
  ) AS wallet_balance_before,
  COALESCE(
    CAST(usage_settlement_snapshots.wallet_balance_after AS DOUBLE PRECISION),
    CAST(usage_record.wallet_balance_after AS DOUBLE PRECISION)
  ) AS wallet_balance_after,
  COALESCE(
    CAST(usage_settlement_snapshots.wallet_recharge_balance_before AS DOUBLE PRECISION),
    CAST(usage_record.wallet_recharge_balance_before AS DOUBLE PRECISION)
  ) AS wallet_recharge_balance_before,
  COALESCE(
    CAST(usage_settlement_snapshots.wallet_recharge_balance_after AS DOUBLE PRECISION),
    CAST(usage_record.wallet_recharge_balance_after AS DOUBLE PRECISION)
  ) AS wallet_recharge_balance_after,
  COALESCE(
    CAST(usage_settlement_snapshots.wallet_gift_balance_before AS DOUBLE PRECISION),
    CAST(usage_record.wallet_gift_balance_before AS DOUBLE PRECISION)
  ) AS wallet_gift_balance_before,
  COALESCE(
    CAST(usage_settlement_snapshots.wallet_gift_balance_after AS DOUBLE PRECISION),
    CAST(usage_record.wallet_gift_balance_after AS DOUBLE PRECISION)
  ) AS wallet_gift_balance_after,
  CAST(usage_settlement_snapshots.provider_monthly_used_usd AS DOUBLE PRECISION) AS provider_monthly_used_usd,
  CAST(
    EXTRACT(
      EPOCH FROM COALESCE(usage_settlement_snapshots.finalized_at, usage_record.finalized_at)
    ) AS BIGINT
  ) AS finalized_at_unix_secs
FROM "usage" AS usage_record
LEFT JOIN usage_settlement_snapshots
  ON usage_settlement_snapshots.request_id = usage_record.request_id
WHERE usage_record.request_id = $1
"#;

const FINALIZE_USAGE_BILLING_SQL: &str = r#"
UPDATE "usage"
SET
  billing_status = $2,
  finalized_at = COALESCE(finalized_at, to_timestamp($3))
WHERE request_id = $1
"#;

const UPSERT_USAGE_SETTLEMENT_SNAPSHOT_SQL: &str = r#"
INSERT INTO usage_settlement_snapshots (
  request_id,
  billing_status,
  wallet_id,
  wallet_balance_before,
  wallet_balance_after,
  wallet_recharge_balance_before,
  wallet_recharge_balance_after,
  wallet_gift_balance_before,
  wallet_gift_balance_after,
  provider_monthly_used_usd,
  finalized_at, quota_covered_amount_usd, wallet_consumed_amount_usd, wallet_debit_amount_usd,
  wallet_recharge_debit_usd, wallet_gift_debit_usd, wallet_overdraft_usd,
  allocation_schema_version, allocation_status
) VALUES (
  $1,
  $2,
  $3,
  $4::text::numeric,
  $5::text::numeric,
  $6::text::numeric,
  $7::text::numeric,
  $8::text::numeric,
  $9::text::numeric,
  $10,
  CASE
    WHEN $11 IS NULL THEN NULL
    ELSE TO_TIMESTAMP($11::double precision)
  END,
  $12::text::numeric, $13::text::numeric, $14::text::numeric, $15::text::numeric,
  $16::text::numeric, $17::text::numeric, $18, $19
)
ON CONFLICT (request_id)
DO UPDATE SET
  billing_status = EXCLUDED.billing_status,
  wallet_id = COALESCE(EXCLUDED.wallet_id, usage_settlement_snapshots.wallet_id),
  wallet_balance_before = COALESCE(
    EXCLUDED.wallet_balance_before,
    usage_settlement_snapshots.wallet_balance_before
  ),
  wallet_balance_after = COALESCE(
    EXCLUDED.wallet_balance_after,
    usage_settlement_snapshots.wallet_balance_after
  ),
  wallet_recharge_balance_before = COALESCE(
    EXCLUDED.wallet_recharge_balance_before,
    usage_settlement_snapshots.wallet_recharge_balance_before
  ),
  wallet_recharge_balance_after = COALESCE(
    EXCLUDED.wallet_recharge_balance_after,
    usage_settlement_snapshots.wallet_recharge_balance_after
  ),
  wallet_gift_balance_before = COALESCE(
    EXCLUDED.wallet_gift_balance_before,
    usage_settlement_snapshots.wallet_gift_balance_before
  ),
  wallet_gift_balance_after = COALESCE(
    EXCLUDED.wallet_gift_balance_after,
    usage_settlement_snapshots.wallet_gift_balance_after
  ),
  provider_monthly_used_usd = COALESCE(
    EXCLUDED.provider_monthly_used_usd,
    usage_settlement_snapshots.provider_monthly_used_usd
  ),
  finalized_at = COALESCE(EXCLUDED.finalized_at, usage_settlement_snapshots.finalized_at),
  quota_covered_amount_usd = EXCLUDED.quota_covered_amount_usd,
  wallet_consumed_amount_usd = EXCLUDED.wallet_consumed_amount_usd,
  wallet_debit_amount_usd = EXCLUDED.wallet_debit_amount_usd,
  wallet_recharge_debit_usd = EXCLUDED.wallet_recharge_debit_usd,
  wallet_gift_debit_usd = EXCLUDED.wallet_gift_debit_usd,
  wallet_overdraft_usd = EXCLUDED.wallet_overdraft_usd,
  allocation_schema_version = EXCLUDED.allocation_schema_version,
  allocation_status = EXCLUDED.allocation_status,
  updated_at = NOW()
"#;

const ENQUEUE_PROVIDER_MONTHLY_USAGE_DELTA_SQL: &str = r#"
INSERT INTO usage_counter_deltas (
  id,
  request_id,
  kind,
  target_id,
  total_cost_usd_delta
) VALUES (
  $1,
  $2,
  'provider_monthly',
  $3,
  $4
)
"#;

#[derive(Debug, Clone)]
pub struct SqlxSettlementRepository {
    tx_runner: PostgresTransactionRunner,
}

impl SqlxSettlementRepository {
    pub fn new(pool: PgPool) -> Self {
        let tx_runner = PostgresTransactionRunner::new(pool);
        Self { tx_runner }
    }
}

fn settlement_from_row(
    row: &sqlx::postgres::PgRow,
) -> Result<StoredUsageSettlement, DataLayerError> {
    Ok(StoredUsageSettlement {
        request_id: row.try_get("request_id").map_postgres_err()?,
        wallet_id: row.try_get("wallet_id").map_postgres_err()?,
        billing_status: row.try_get("billing_status").map_postgres_err()?,
        wallet_balance_before: row.try_get("wallet_balance_before").map_postgres_err()?,
        wallet_balance_after: row.try_get("wallet_balance_after").map_postgres_err()?,
        wallet_recharge_balance_before: row
            .try_get("wallet_recharge_balance_before")
            .map_postgres_err()?,
        wallet_recharge_balance_after: row
            .try_get("wallet_recharge_balance_after")
            .map_postgres_err()?,
        wallet_gift_balance_before: row
            .try_get("wallet_gift_balance_before")
            .map_postgres_err()?,
        wallet_gift_balance_after: row
            .try_get("wallet_gift_balance_after")
            .map_postgres_err()?,
        provider_monthly_used_usd: row
            .try_get("provider_monthly_used_usd")
            .map_postgres_err()?,
        finalized_at_unix_secs: row
            .try_get::<Option<i64>, _>("finalized_at_unix_secs")
            .map_postgres_err()?
            .map(|value| value as u64),
    })
}

async fn enqueue_provider_monthly_usage_delta<'e, E>(
    executor: E,
    request_id: &str,
    provider_id: &str,
    total_cost_usd_delta: f64,
) -> Result<(), DataLayerError>
where
    E: sqlx::Executor<'e, Database = sqlx::Postgres>,
{
    let request_id = request_id.trim();
    let provider_id = provider_id.trim();
    if request_id.is_empty() || provider_id.is_empty() || total_cost_usd_delta == 0.0 {
        return Ok(());
    }
    if !total_cost_usd_delta.is_finite() {
        return Err(DataLayerError::UnexpectedValue(format!(
            "provider monthly usage delta is not finite for {provider_id}"
        )));
    }

    sqlx::query(ENQUEUE_PROVIDER_MONTHLY_USAGE_DELTA_SQL)
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(request_id)
        .bind(provider_id)
        .bind(total_cost_usd_delta)
        .execute(executor)
        .await
        .map_postgres_err()?;
    Ok(())
}

#[async_trait]
impl SettlementWriteRepository for SqlxSettlementRepository {
    async fn reserve_usage_policy_request(
        &self,
        input: ReserveUsagePolicyRequestInput,
    ) -> Result<ReserveUsagePolicyRequestOutcome, DataLayerError> {
        self.reserve_usage_policy_request_transaction(input).await
    }

    async fn release_usage_policy_request_admission(
        &self,
        input: ReleaseUsagePolicyRequestAdmissionInput,
    ) -> Result<Option<StoredUsagePolicyRequestAdmission>, DataLayerError> {
        self.release_usage_policy_request_admission_transaction(input)
            .await
    }

    async fn cleanup_usage_policy_request_admissions(
        &self,
        now_unix_secs: u64,
        batch_size: usize,
    ) -> Result<usize, DataLayerError> {
        self.cleanup_usage_policy_request_admissions_transaction(now_unix_secs, batch_size)
            .await
    }

    async fn reserve_usage_policy_cost(
        &self,
        input: ReserveUsagePolicyCostInput,
    ) -> Result<ReserveUsagePolicyCostOutcome, DataLayerError> {
        self.reserve_usage_policy_cost_transaction(input).await
    }

    async fn reconcile_usage_policy_cost(
        &self,
        input: ReconcileUsagePolicyCostInput,
    ) -> Result<Option<StoredUsagePolicyCostReservation>, DataLayerError> {
        self.reconcile_usage_policy_cost_transaction(input).await
    }

    async fn cleanup_usage_policy_cost_reservations(
        &self,
        now_unix_secs: u64,
        batch_size: usize,
    ) -> Result<usize, DataLayerError> {
        self.cleanup_usage_policy_cost_reservations_transaction(now_unix_secs, batch_size)
            .await
    }

    async fn settle_usage(
        &self,
        input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        input.validate()?;
        self.tx_runner
            .run_read_write(|tx| Box::pin(settle_locked(tx, input)))
            .await
    }
}

#[derive(Default)]
struct Allocation {
    quota: Usd,
    wallet: Option<WalletChange>,
}

fn terminal(status: &str) -> bool {
    matches!(status, "settled" | "void" | "insufficient_quota")
}

async fn settle_locked(
    tx: &mut PostgresTransaction,
    input: UsageSettlementInput,
) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
    let key = input.api_key_id.as_deref().filter(|id| !id.is_empty());
    let Some(locked) = sqlx::query(LOCK_USAGE_SQL)
        .bind(&input.request_id)
        .bind(key)
        .fetch_optional(&mut **tx)
        .await
        .map_postgres_err()?
    else {
        return Ok(None);
    };
    let row_status: &str = locked.try_get("row_status").map_postgres_err()?;
    let snapshot_status: Option<&str> = locked.try_get("snapshot_status").map_postgres_err()?;
    if terminal(row_status) || snapshot_status.is_some_and(terminal) {
        let row = sqlx::query(FIND_USAGE_FOR_SETTLEMENT_SQL)
            .bind(&input.request_id)
            .fetch_one(&mut **tx)
            .await
            .map_postgres_err()?;
        let mut receipt = settlement_from_row(&row)?;
        if !terminal(&receipt.billing_status) {
            receipt.billing_status = row_status.to_owned();
        }
        return Ok(Some(receipt));
    }

    let finalized_at = input.finalized_at_unix_secs.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    });
    let finalized_at_secs = i64::try_from(finalized_at)
        .map_err(|_| DataLayerError::InvalidInput("finalized_at overflow".into()))?;
    let mut receipt = StoredUsageSettlement::for_request(
        input.request_id.clone(),
        settlement_billing_status_for_usage_status(&input.status).to_owned(),
        Some(finalized_at),
    );
    let mut allocation = Allocation::default();
    if receipt.billing_status == "settled" {
        let standalone = input.api_key_is_standalone
            || locked.try_get::<bool, _>("standalone").map_postgres_err()?
            || locked
                .try_get::<bool, _>("captured_standalone")
                .map_postgres_err()?;
        let wallet_only: bool = locked.try_get("wallet_only").map_postgres_err()?;
        allocation = apply_charge(tx, &input, &mut receipt, standalone, wallet_only).await?;
    }

    if receipt.billing_status == "settled" {
        if let Some(provider) = input.provider_id.as_deref().filter(|id| !id.is_empty()) {
            enqueue_provider_monthly_usage_delta(
                &mut **tx,
                &input.request_id,
                provider,
                input.actual_total_cost_usd,
            )
            .await?;
        }
    }
    write_snapshot(tx, &receipt, &allocation).await?;
    sqlx::query(FINALIZE_USAGE_BILLING_SQL)
        .bind(&input.request_id)
        .bind(&receipt.billing_status)
        .bind(finalized_at_secs)
        .execute(&mut **tx)
        .await
        .map_postgres_err()?;
    Ok(Some(receipt))
}

async fn apply_charge(
    tx: &mut PostgresTransaction,
    input: &UsageSettlementInput,
    receipt: &mut StoredUsageSettlement,
    standalone: bool,
    wallet_only: bool,
) -> Result<Allocation, DataLayerError> {
    let charge = Usd::from_cost(settlement_billable_cost_usd(input))
        .ok_or_else(|| DataLayerError::InvalidInput("invalid settlement cost".into()))?;
    let owner = input.user_id.as_deref().filter(|id| !id.is_empty());
    let key = input.api_key_id.as_deref().filter(|id| !id.is_empty());
    let wallet = wallet::LockedWallet::find(tx, key, owner, standalone).await?;
    let coverage = WalletCoverage::for_settlement(wallet.as_ref().map(|wallet| &wallet.balance));
    let quota = match owner {
        Some(user_id) if !standalone && !wallet_only && charge > Usd::ZERO => {
            DailyQuota::lock(tx, user_id).await?
        }
        _ => DailyQuota::default(),
    };
    let plan = quota.allocate(charge, coverage)?;
    let mut allocation = Allocation::default();
    if let Some(wallet) = &wallet {
        let remaining = plan
            .as_ref()
            .map_or(Usd::ZERO, |plan| plan.remaining_charge);
        let change = wallet
            .balance
            .settle(remaining)
            .map_err(|error| DataLayerError::UnexpectedValue(error.to_string()))?;
        receipt.record_wallet(wallet.id.clone(), &change)?;
        allocation.wallet = Some(change);
    }

    let Some(plan) = plan else {
        receipt.billing_status = "insufficient_quota".to_owned();
        return Ok(allocation);
    };
    if let Some(user_id) = owner {
        quota.write(tx, user_id, &input.request_id, &plan).await?;
    }
    allocation.quota = plan.covered;
    if let (Some(wallet), Some(change)) = (&wallet, allocation.wallet) {
        if change.consumed > Usd::ZERO {
            wallet.save(tx, change.after).await?;
        }
    }
    Ok(allocation)
}

async fn write_snapshot(
    tx: &mut PostgresTransaction,
    receipt: &StoredUsageSettlement,
    allocation: &Allocation,
) -> Result<(), DataLayerError> {
    let change = allocation.wallet;
    let before = change.map(|wallet| wallet.before);
    let after = change.map(|wallet| wallet.after);
    let total = |wallet: aether_wallet::WalletBalance| {
        wallet
            .total()
            .map(|value| value.to_string())
            .map_err(|error| DataLayerError::UnexpectedValue(error.to_string()))
    };
    let complete = receipt.billing_status == "settled";
    let amount = |value: Usd| complete.then(|| value.to_string());
    let debit = change.map(|wallet| wallet.debit).unwrap_or_default();

    sqlx::query(UPSERT_USAGE_SETTLEMENT_SNAPSHOT_SQL)
        .bind(&receipt.request_id)
        .bind(&receipt.billing_status)
        .bind(receipt.wallet_id.as_deref())
        .bind(before.map(total).transpose()?)
        .bind(after.map(total).transpose()?)
        .bind(before.map(|wallet| wallet.recharge.to_string()))
        .bind(after.map(|wallet| wallet.recharge.to_string()))
        .bind(before.map(|wallet| wallet.gift.to_string()))
        .bind(after.map(|wallet| wallet.gift.to_string()))
        .bind(receipt.provider_monthly_used_usd)
        .bind(receipt.finalized_at_unix_secs.map(|value| value as f64))
        .bind(amount(allocation.quota))
        .bind(amount(change.map_or(Usd::ZERO, |wallet| wallet.consumed)))
        .bind(amount(change.map_or(Usd::ZERO, WalletChange::debited)))
        .bind(amount(debit.recharge))
        .bind(amount(debit.gift))
        .bind(amount(debit.overdraft))
        .bind(complete.then_some(1_i32))
        .bind(complete.then_some("complete"))
        .execute(&mut **tx)
        .await
        .map_postgres_err()?;
    Ok(())
}
