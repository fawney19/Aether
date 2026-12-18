//! One definition of active grants, reset dates, usage and user opt-in for
//! admission reads and transactional settlement.
use aether_billing_pricing::Usd;
use aether_data_contracts::repository::billing::UserDailyQuotaAvailabilityRecord;
use aether_data_contracts::DataLayerError;
use aether_wallet::{
    allocate_quota, DailyQuotaGrant, QuotaAllocation, QuotaBalance, WalletCoverage,
};
use sqlx::{PgConnection, Row};

use crate::{error::SqlxResultExt, PostgresTransaction};

const ACTIVE: &str = r#"
SELECT e.id, e.entitlements_snapshot, e.expires_at, e.created_at
FROM user_plan_entitlements AS e
WHERE e.user_id = $1 AND e.status = 'active'
  AND e.starts_at <= NOW() AND e.expires_at > NOW()
ORDER BY e.expires_at, e.created_at, e.id
"#;

// Always return the preference, including when the last entitlement has expired.
// Only the entitlement subquery may take row locks. Keep their order stable.
fn active_query(lock: bool) -> String {
    let clause = if lock { "FOR UPDATE OF e" } else { "" };
    format!(
        r#"
SELECT g.id, g.entitlements_snapshot, NOW() AS reference_time,
       COALESCE(p.allow_wallet_overage, false) AS allow_wallet_overage
FROM (VALUES ($1::text)) AS u(id)
LEFT JOIN user_preferences p ON p.user_id = u.id
LEFT JOIN ({ACTIVE} {clause}) g ON true
ORDER BY g.expires_at, g.created_at, g.id
"#
    )
}

// This MUST be a separate statement after acquiring the entitlement locks. At
// READ COMMITTED a waiter needs a fresh snapshot to observe its predecessor's debit.
const USED: &str = r#"
SELECT (SELECT COALESCE(SUM(amount_usd), 0)::text
        FROM entitlement_usage_ledgers l
        WHERE l.user_entitlement_id = g.id AND l.usage_date = g.day)
FROM unnest($1::text[], $2::text[]) WITH ORDINALITY AS g(id, day, position)
ORDER BY g.position
"#;

const WRITE: &str = r#"
INSERT INTO entitlement_usage_ledgers (
    id, user_entitlement_id, user_id, request_id, amount_usd,
    balance_before, balance_after, usage_date, created_at
)
SELECT row_id, entitlement, $1, $2, amount::numeric, initial::numeric,
       remaining::numeric, day, NOW()
FROM unnest($3::text[], $4::text[], $5::text[], $6::text[], $7::text[], $8::text[])
    AS debits(row_id, entitlement, amount, initial, remaining, day)
"#;

fn invalid_quota() -> DataLayerError {
    DataLayerError::UnexpectedValue("invalid daily quota or usage ledger amount".into())
}

#[derive(Default, Debug)]
pub(crate) struct DailyQuota {
    ids: Vec<String>,
    dates: Vec<String>,
    balances: Vec<QuotaBalance>,
    allow_wallet_overage: bool,
}

impl DailyQuota {
    pub(crate) async fn read(
        conn: &mut PgConnection,
        user_id: &str,
    ) -> Result<Self, DataLayerError> {
        static READ: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| active_query(false));
        Self::load(conn, user_id, &READ).await
    }

    pub(crate) async fn lock(
        tx: &mut PostgresTransaction,
        user_id: &str,
    ) -> Result<Self, DataLayerError> {
        // The shared billing plan and user preferences remain unlocked.
        static LOCK: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| active_query(true));
        Self::load(tx, user_id, &LOCK).await
    }

    async fn load(
        conn: &mut PgConnection,
        user_id: &str,
        query: &str,
    ) -> Result<Self, DataLayerError> {
        let rows = sqlx::query(query)
            .bind(user_id)
            .fetch_all(&mut *conn)
            .await
            .map_postgres_err()?;
        let mut quota = Self::default();
        for row in rows {
            quota.allow_wallet_overage = row.try_get("allow_wallet_overage").map_postgres_err()?;
            let Some(id) = row.try_get::<Option<String>, _>("id").map_postgres_err()? else {
                continue;
            };
            let snapshot: serde_json::Value =
                row.try_get("entitlements_snapshot").map_postgres_err()?;
            let items = snapshot.as_array().ok_or_else(invalid_quota)?;
            let Some(grant) = DailyQuotaGrant::parse(items)
                .map_err(|message| DataLayerError::InvalidInput(message.into()))?
            else {
                continue;
            };
            let now = row.try_get("reference_time").map_postgres_err()?;
            quota.ids.push(id);
            quota.dates.push(grant.usage_date(now).to_string());
            quota.balances.push(QuotaBalance {
                limit: grant.limit,
                used: Usd::ZERO,
            });
        }
        if quota.ids.is_empty() {
            return Ok(quota);
        }
        let totals = sqlx::query_scalar::<_, String>(USED)
            .bind(&quota.ids)
            .bind(&quota.dates)
            .fetch_all(conn)
            .await
            .map_postgres_err()?;
        if totals.len() != quota.balances.len() {
            return Err(invalid_quota());
        }
        for (balance, total) in quota.balances.iter_mut().zip(totals) {
            balance.used = total.parse().map_err(|_| invalid_quota())?;
            balance.remaining().map_err(|_| invalid_quota())?;
        }
        Ok(quota)
    }

    pub(crate) fn availability(&self) -> Result<UserDailyQuotaAvailabilityRecord, DataLayerError> {
        let mut total = Usd::ZERO;
        let mut remaining = Usd::ZERO;
        for grant in &self.balances {
            total = total.checked_add(grant.limit).ok_or_else(invalid_quota)?;
            remaining = remaining
                .checked_add(grant.remaining().map_err(|_| invalid_quota())?)
                .ok_or_else(invalid_quota)?;
        }
        Ok(UserDailyQuotaAvailabilityRecord {
            has_active_daily_quota: !self.balances.is_empty(),
            total_quota_usd: total.as_f64(),
            used_usd: total
                .difference(remaining)
                .ok_or_else(invalid_quota)?
                .as_f64(),
            remaining_usd: remaining.as_f64(),
            allow_wallet_overage: self.allow_wallet_overage,
        })
    }

    pub(crate) fn allocate(
        &self,
        charge: Usd,
        wallet: WalletCoverage,
    ) -> Result<Option<QuotaAllocation>, DataLayerError> {
        allocate_quota(charge, &self.balances, self.allow_wallet_overage, wallet)
            .map_err(|error| DataLayerError::UnexpectedValue(error.to_string()))
    }

    pub(crate) async fn write(
        &self,
        tx: &mut PostgresTransaction,
        user_id: &str,
        request_id: &str,
        allocation: &QuotaAllocation,
    ) -> Result<(), DataLayerError> {
        let count = allocation.debits.len();
        if count == 0 {
            return Ok(());
        }
        let mut row_ids = Vec::with_capacity(count);
        let mut grants = Vec::with_capacity(count);
        let mut amounts = Vec::with_capacity(count);
        let mut before = Vec::with_capacity(count);
        let mut after = Vec::with_capacity(count);
        let mut dates = Vec::with_capacity(count);
        for debit in &allocation.debits {
            row_ids.push(uuid::Uuid::new_v4().to_string());
            grants.push(self.ids[debit.index].as_str());
            dates.push(self.dates[debit.index].as_str());
            amounts.push(debit.amount.to_string());
            before.push(debit.before.to_string());
            after.push(debit.after.to_string());
        }
        // Replays are handled by the locked request. A conflicting ledger here
        // means inconsistent state, so roll back rather than claiming credit.
        let written = sqlx::query(WRITE)
            .bind(user_id)
            .bind(request_id)
            .bind(row_ids)
            .bind(grants)
            .bind(amounts)
            .bind(before)
            .bind(after)
            .bind(dates)
            .execute(&mut **tx)
            .await
            .map_postgres_err()?
            .rows_affected();
        if written != count as u64 {
            return Err(invalid_quota());
        }
        Ok(())
    }
}
