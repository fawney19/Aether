use aether_data_contracts::DataLayerError;
use aether_wallet::{WalletBalance, WalletLimitMode};
use sqlx::Row;

use crate::{error::SqlxResultExt, PostgresTransaction};

// Both lookup columns have unique indexes. A key-specific wallet has priority.
// NULLS LAST keeps the owner wallet behind the key wallet.
pub(super) const LOCK_WALLET: &str = r#"
SELECT id, balance::text AS recharge, gift_balance::text AS gift,
       total_consumed::text AS consumed, limit_mode
FROM wallets
WHERE api_key_id = $1 OR (NOT $3 AND user_id = $2)
ORDER BY (api_key_id = $1) DESC NULLS LAST
LIMIT 1 FOR UPDATE
"#;

pub(super) struct LockedWallet {
    pub id: String,
    pub balance: WalletBalance,
}

impl LockedWallet {
    pub async fn find(
        tx: &mut PostgresTransaction,
        key: Option<&str>,
        owner: Option<&str>,
        standalone: bool,
    ) -> Result<Option<Self>, DataLayerError> {
        if key.is_none() && (standalone || owner.is_none()) {
            return Ok(None);
        }
        let Some(row) = sqlx::query(LOCK_WALLET)
            .bind(key)
            .bind(owner)
            .bind(standalone)
            .fetch_optional(&mut **tx)
            .await
            .map_postgres_err()?
        else {
            return Ok(None);
        };
        let amount = |name: &str| {
            row.try_get::<&str, _>(name)
                .map_postgres_err()?
                .parse()
                .map_err(|_| DataLayerError::UnexpectedValue(format!("invalid wallet {name}")))
        };
        let balance = WalletBalance {
            recharge: amount("recharge")?,
            gift: amount("gift")?,
            consumed: amount("consumed")?,
            mode: WalletLimitMode::parse(row.try_get("limit_mode").map_postgres_err()?),
        }
        .validate()
        .map_err(|error| DataLayerError::UnexpectedValue(error.to_string()))?;
        Ok(Some(Self {
            id: row.try_get("id").map_postgres_err()?,
            balance,
        }))
    }

    pub async fn save(
        &self,
        tx: &mut PostgresTransaction,
        after: WalletBalance,
    ) -> Result<(), DataLayerError> {
        let result = sqlx::query(
            r#"
UPDATE wallets SET balance = $2::text::numeric, gift_balance = $3::text::numeric,
    total_consumed = $4::text::numeric, updated_at = NOW()
WHERE id = $1
"#,
        )
        .bind(&self.id)
        .bind(after.recharge.to_string())
        .bind(after.gift.to_string())
        .bind(after.consumed.to_string())
        .execute(&mut **tx)
        .await
        .map_postgres_err()?;
        if result.rows_affected() != 1 {
            return Err(DataLayerError::UnexpectedValue(
                "locked wallet update failed".into(),
            ));
        }
        Ok(())
    }
}
