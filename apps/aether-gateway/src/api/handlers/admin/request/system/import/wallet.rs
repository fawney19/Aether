//! Normalize and synchronize imported user and standalone API key wallet targets.
use super::super::AdminAppState;
use super::user_fields::{
    imported_optional_bool, imported_optional_f64, imported_optional_string,
    imported_rfc3339_to_unix_secs, validate_imported_decimal_storage,
};
use super::{AggregateMutationJournal, ExistingWalletMutation, ImportedWalletTarget, WalletOwner};
use crate::GatewayError;
use aether_data_runtime::repository::wallet::StoredWalletSnapshot;
use serde_json::{Map, Value};

pub(super) fn normalize_imported_wallet_target(
    wallet: Option<&Map<String, Value>>,
    unlimited: bool,
) -> Result<ImportedWalletTarget, String> {
    let gift_balance = imported_optional_f64(
        wallet.and_then(|map| map.get("gift_balance")),
        "wallet.gift_balance",
    )?
    .unwrap_or(0.0)
    .max(0.0);
    let recharge_balance = if let Some(map) = wallet {
        if map.contains_key("recharge_balance") {
            imported_optional_f64(map.get("recharge_balance"), "wallet.recharge_balance")?
                .unwrap_or(0.0)
        } else if map.contains_key("refundable_balance") {
            imported_optional_f64(map.get("refundable_balance"), "wallet.refundable_balance")?
                .unwrap_or(0.0)
        } else {
            let total_balance =
                imported_optional_f64(map.get("balance"), "wallet.balance")?.unwrap_or(0.0);
            total_balance - gift_balance
        }
    } else {
        0.0
    };
    let limit_mode = if let Some(map) = wallet {
        if let Some(mode) = imported_optional_string(map.get("limit_mode"))? {
            match mode.to_ascii_lowercase().as_str() {
                "finite" => "finite".to_string(),
                "unlimited" => "unlimited".to_string(),
                _ => return Err("wallet.limit_mode 仅支持 finite / unlimited".to_string()),
            }
        } else if imported_optional_bool(map.get("unlimited"))?.unwrap_or(unlimited) {
            "unlimited".to_string()
        } else {
            "finite".to_string()
        }
    } else if unlimited {
        "unlimited".to_string()
    } else {
        "finite".to_string()
    };
    let currency = imported_optional_string(wallet.and_then(|map| map.get("currency")))?
        .unwrap_or_else(|| "USD".to_string());
    let status = imported_optional_string(wallet.and_then(|map| map.get("status")))?
        .unwrap_or_else(|| "active".to_string());
    if currency.chars().count() > 3 {
        return Err("wallet.currency 最多允许 3 个字符".to_string());
    }
    if status.chars().count() > 20 {
        return Err("wallet.status 最多允许 20 个字符".to_string());
    }
    let imported_total_recharged = imported_optional_f64(
        wallet.and_then(|map| map.get("total_recharged")),
        "wallet.total_recharged",
    )?;
    let total_recharged = imported_total_recharged.unwrap_or_else(|| recharge_balance.max(0.0));
    if total_recharged < 0.0 {
        return Err("wallet.total_recharged 必须是非负有限数值".to_string());
    }
    let imported_total_consumed = imported_optional_f64(
        wallet.and_then(|map| map.get("total_consumed")),
        "wallet.total_consumed",
    )?;
    let total_consumed = imported_total_consumed.unwrap_or(0.0);
    if total_consumed < 0.0 {
        return Err("wallet.total_consumed 必须是非负有限数值".to_string());
    }
    let imported_total_refunded = imported_optional_f64(
        wallet.and_then(|map| map.get("total_refunded")),
        "wallet.total_refunded",
    )?;
    let total_refunded = imported_total_refunded.unwrap_or(0.0);
    if total_refunded < 0.0 {
        return Err("wallet.total_refunded 必须是非负有限数值".to_string());
    }
    let total_adjusted = imported_optional_f64(
        wallet.and_then(|map| map.get("total_adjusted")),
        "wallet.total_adjusted",
    )?
    .unwrap_or(gift_balance);
    let updated_at_unix_secs = imported_rfc3339_to_unix_secs(
        wallet.and_then(|map| map.get("updated_at")),
        "wallet.updated_at",
    )?;

    for (field_name, value) in [
        ("wallet.recharge_balance", recharge_balance),
        ("wallet.gift_balance", gift_balance),
        ("wallet.total_recharged", total_recharged),
        ("wallet.total_consumed", total_consumed),
        ("wallet.total_refunded", total_refunded),
        ("wallet.total_adjusted", total_adjusted),
    ] {
        validate_imported_decimal_storage(value, field_name)?;
    }

    Ok(ImportedWalletTarget {
        recharge_balance,
        gift_balance,
        limit_mode,
        currency,
        status,
        total_recharged,
        total_consumed,
        total_refunded,
        total_adjusted,
        updated_at_unix_secs,
    })
}

impl<'a> AdminAppState<'a> {
    pub(super) async fn sync_imported_user_wallet(
        &self,
        user_id: &str,
        wallet_target: &ImportedWalletTarget,
        label: &str,
        mut mutation_journal: Option<&mut AggregateMutationJournal>,
    ) -> Result<(), GatewayError> {
        let initialized = self
            .initialize_auth_user_wallet_with_outcome(user_id, 0.0, false)
            .await?;
        let Some(initialized) = initialized else {
            return Err(GatewayError::Internal(format!(
                "failed to initialize imported wallet for {label}"
            )));
        };
        if initialized.wallet.user_id.as_deref() != Some(user_id)
            || initialized.wallet.api_key_id.is_some()
        {
            return Err(GatewayError::Internal(format!(
                "imported user wallet owner does not match {label}"
            )));
        }
        let created_wallet_id = initialized.created.then(|| initialized.wallet.id.clone());
        let existing_wallet_key =
            (!initialized.created).then(|| (user_id.to_string(), initialized.wallet.id.clone()));
        // Record only a row this invocation actually created. The repository returns this bit
        // from the same atomic operation, so a concurrent initializer's wallet is never treated
        // as import-owned and later deleted during compensation. The initial snapshot is a
        // fallback for a failure before the imported values are persisted; a later successful
        // sync replaces it with the complete post-import snapshot.
        if let Some(wallet_id) = created_wallet_id.as_ref() {
            if let Some(journal) = mutation_journal.as_deref_mut() {
                journal.user_wallet_snapshots.insert(
                    (user_id.to_string(), wallet_id.clone()),
                    initialized.wallet.clone(),
                );
            }
        }
        if let Some(key) = existing_wallet_key.as_ref() {
            if let Some(journal) = mutation_journal.as_deref_mut() {
                journal
                    .existing_user_wallets
                    .entry(key.clone())
                    .or_insert_with(|| ExistingWalletMutation {
                        before: initialized.wallet.clone(),
                        after: None,
                    });
            }
        }
        let synced = self
            .sync_wallet_snapshot(WalletOwner::User(user_id), wallet_target, label)
            .await?;
        if let Some(key) = existing_wallet_key.as_ref() {
            if let Some(journal) = mutation_journal.as_deref_mut() {
                if let Some(mutation) = journal.existing_user_wallets.get_mut(key) {
                    mutation.after = Some(synced.clone());
                }
            }
        }
        if !Self::imported_wallet_snapshot_matches_target(&synced, wallet_target) {
            return Err(GatewayError::Internal(format!(
                "persisted imported wallet snapshot changed during sync for {label}"
            )));
        }
        if let Some(wallet_id) = created_wallet_id {
            if let Some(journal) = mutation_journal {
                journal
                    .user_wallet_snapshots
                    .insert((user_id.to_string(), wallet_id), synced);
            }
        }
        Ok(())
    }

    pub(super) async fn sync_imported_api_key_wallet(
        &self,
        api_key_id: &str,
        wallet_target: &ImportedWalletTarget,
        label: &str,
        mut mutation_journal: Option<&mut AggregateMutationJournal>,
    ) -> Result<(), GatewayError> {
        let initialized = self
            .initialize_auth_api_key_wallet_with_outcome(api_key_id, 0.0, false)
            .await?;
        let Some(initialized) = initialized else {
            return Err(GatewayError::Internal(format!(
                "failed to initialize imported wallet for {label}"
            )));
        };
        if initialized.wallet.api_key_id.as_deref() != Some(api_key_id)
            || initialized.wallet.user_id.is_some()
        {
            return Err(GatewayError::Internal(format!(
                "imported API-key wallet owner does not match {label}"
            )));
        }
        let created_wallet_id = initialized.created.then(|| initialized.wallet.id.clone());
        let existing_wallet_key =
            (!initialized.created).then(|| (api_key_id.to_string(), initialized.wallet.id.clone()));
        if let Some(wallet_id) = created_wallet_id.as_ref() {
            if let Some(journal) = mutation_journal.as_deref_mut() {
                journal.api_key_wallet_snapshots.insert(
                    (api_key_id.to_string(), wallet_id.clone()),
                    initialized.wallet.clone(),
                );
            }
        }
        if let Some(key) = existing_wallet_key.as_ref() {
            if let Some(journal) = mutation_journal.as_deref_mut() {
                journal
                    .existing_api_key_wallets
                    .entry(key.clone())
                    .or_insert_with(|| ExistingWalletMutation {
                        before: initialized.wallet.clone(),
                        after: None,
                    });
            }
        }
        let synced = self
            .sync_wallet_snapshot(WalletOwner::ApiKey(api_key_id), wallet_target, label)
            .await?;
        if let Some(key) = existing_wallet_key.as_ref() {
            if let Some(journal) = mutation_journal.as_deref_mut() {
                if let Some(mutation) = journal.existing_api_key_wallets.get_mut(key) {
                    mutation.after = Some(synced.clone());
                }
            }
        }
        if !Self::imported_wallet_snapshot_matches_target(&synced, wallet_target) {
            return Err(GatewayError::Internal(format!(
                "persisted imported wallet snapshot changed during sync for {label}"
            )));
        }
        if let Some(wallet_id) = created_wallet_id {
            if let Some(journal) = mutation_journal {
                journal
                    .api_key_wallet_snapshots
                    .insert((api_key_id.to_string(), wallet_id), synced);
            }
        }
        Ok(())
    }

    async fn sync_wallet_snapshot(
        &self,
        owner: WalletOwner<'_>,
        wallet_target: &ImportedWalletTarget,
        label: &str,
    ) -> Result<StoredWalletSnapshot, GatewayError> {
        let updated = match owner {
            WalletOwner::User(user_id) => {
                self.update_auth_user_wallet_snapshot(
                    user_id,
                    wallet_target.recharge_balance,
                    wallet_target.gift_balance,
                    &wallet_target.limit_mode,
                    &wallet_target.currency,
                    &wallet_target.status,
                    wallet_target.total_recharged,
                    wallet_target.total_consumed,
                    wallet_target.total_refunded,
                    wallet_target.total_adjusted,
                    wallet_target.updated_at_unix_secs,
                )
                .await?
            }
            WalletOwner::ApiKey(api_key_id) => {
                self.update_auth_api_key_wallet_snapshot(
                    api_key_id,
                    wallet_target.recharge_balance,
                    wallet_target.gift_balance,
                    &wallet_target.limit_mode,
                    &wallet_target.currency,
                    &wallet_target.status,
                    wallet_target.total_recharged,
                    wallet_target.total_consumed,
                    wallet_target.total_refunded,
                    wallet_target.total_adjusted,
                    wallet_target.updated_at_unix_secs,
                )
                .await?
            }
        };
        let Some(updated) = updated else {
            return Err(GatewayError::Internal(format!(
                "failed to persist imported wallet snapshot for {label}"
            )));
        };
        Ok(updated)
    }

    fn imported_wallet_snapshot_matches_target(
        snapshot: &StoredWalletSnapshot,
        target: &ImportedWalletTarget,
    ) -> bool {
        const AMOUNT_EPSILON_USD: f64 = 0.00000001;
        let amount_matches = |actual: f64, expected: f64| {
            actual.is_finite()
                && expected.is_finite()
                && (actual - expected).abs() <= AMOUNT_EPSILON_USD
        };
        amount_matches(snapshot.balance, target.recharge_balance)
            && amount_matches(snapshot.gift_balance, target.gift_balance)
            && snapshot.limit_mode == target.limit_mode
            && snapshot.currency == target.currency
            && snapshot.status == target.status
            && amount_matches(snapshot.total_recharged, target.total_recharged)
            && amount_matches(snapshot.total_consumed, target.total_consumed)
            && amount_matches(snapshot.total_refunded, target.total_refunded)
            && amount_matches(snapshot.total_adjusted, target.total_adjusted)
            && target
                .updated_at_unix_secs
                .is_none_or(|expected| snapshot.updated_at_unix_secs == expected)
    }
}
