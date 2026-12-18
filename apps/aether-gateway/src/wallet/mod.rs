mod access;

pub(crate) use access::{
    local_rejection_from_wallet_access, read_funding, resolve_wallet_auth_gate,
    resolve_wallet_auth_gate_uncached, FundingRead,
};
