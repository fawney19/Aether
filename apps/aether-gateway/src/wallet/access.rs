use crate::data::auth::GatewayAuthApiKeySnapshot;
use crate::identity::GatewayLocalAuthRejection;
use crate::observability::stage_metrics::observe_gateway_stage_ms;
use crate::{AppState, GatewayError};
use aether_wallet::{Funding, WalletAccessDecision, WalletAccessFailure};

#[derive(Debug, Clone, Copy)]
pub(crate) enum FundingRead {
    Access { use_cache: bool },
    Capacity { wallet_only: bool },
}

pub(crate) async fn resolve_wallet_auth_gate(
    state: &AppState,
    auth_snapshot: &GatewayAuthApiKeySnapshot,
) -> Result<Option<WalletAccessDecision>, GatewayError> {
    resolve_wallet_auth_gate_with_cache(state, auth_snapshot, true).await
}

pub(crate) async fn resolve_wallet_auth_gate_uncached(
    state: &AppState,
    auth_snapshot: &GatewayAuthApiKeySnapshot,
) -> Result<Option<WalletAccessDecision>, GatewayError> {
    resolve_wallet_auth_gate_with_cache(state, auth_snapshot, false).await
}

async fn resolve_wallet_auth_gate_with_cache(
    state: &AppState,
    auth_snapshot: &GatewayAuthApiKeySnapshot,
    use_cache: bool,
) -> Result<Option<WalletAccessDecision>, GatewayError> {
    if !state.has_wallet_data_reader() {
        return Ok(None);
    }

    let funding = read_funding(
        state,
        &auth_snapshot.user_id,
        &auth_snapshot.api_key_id,
        auth_snapshot.api_key_is_standalone,
        FundingRead::Access { use_cache },
    )
    .await?;
    Ok(Some(funding.access()))
}

/// Both reads participate in the existing auth database gate and single-flight
/// caches. Each releases its permit independently, including with a gate of one.
pub(crate) async fn read_funding(
    state: &AppState,
    user_id: &str,
    api_key_id: &str,
    standalone: bool,
    mode: FundingRead,
) -> Result<Funding, GatewayError> {
    let use_cache = !matches!(mode, FundingRead::Access { use_cache: false });
    let capacity = matches!(mode, FundingRead::Capacity { .. });
    let read_wallet = async {
        let started = std::time::Instant::now();
        let result = if use_cache {
            state
                .read_wallet_snapshot_for_auth(user_id, api_key_id, standalone)
                .await
        } else {
            state
                .read_wallet_snapshot_for_auth_uncached(user_id, api_key_id, standalone)
                .await
        };
        if capacity {
            observe_gateway_stage_ms("auth_capacity_wallet", started.elapsed().as_millis() as u64);
        }
        result.map(|wallet| wallet.map(|wallet| wallet.funds()))
    };
    let read_quota = async {
        if standalone || matches!(mode, FundingRead::Capacity { wallet_only: true }) {
            return Ok::<_, GatewayError>(None);
        }
        let started = std::time::Instant::now();
        let result = if use_cache {
            state
                .find_user_daily_quota_availability_for_auth(user_id)
                .await
        } else {
            state
                .find_user_daily_quota_availability_for_auth_uncached(user_id)
                .await
        };
        if capacity {
            observe_gateway_stage_ms("auth_capacity_quota", started.elapsed().as_millis() as u64);
        }
        result.map(|quota| quota.and_then(|quota| quota.daily_allowance()))
    };
    let (wallet, daily) = tokio::join!(read_wallet, read_quota);
    Ok(Funding {
        wallet: wallet?,
        daily: daily?,
    })
}

pub(crate) fn local_rejection_from_wallet_access(
    decision: &WalletAccessDecision,
) -> Option<GatewayLocalAuthRejection> {
    match decision.failure.as_ref() {
        Some(WalletAccessFailure::WalletUnavailable) => {
            Some(GatewayLocalAuthRejection::WalletUnavailable)
        }
        Some(WalletAccessFailure::BalanceDenied) => {
            Some(GatewayLocalAuthRejection::BalanceDenied {
                remaining: decision.remaining,
            })
        }
        None => None,
    }
}

#[cfg(test)]
mod tests;
