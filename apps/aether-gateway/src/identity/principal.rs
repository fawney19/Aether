use super::credentials::hash_api_key;
use super::types::{
    GatewayExtractedCredentials, GatewayPrimaryCredential, GatewayPrincipalCandidate,
};

pub(super) fn derive_principal_candidate(
    credentials: &GatewayExtractedCredentials,
) -> Option<GatewayPrincipalCandidate> {
    if let Some(trusted_headers) = credentials.trusted_headers.clone() {
        return Some(GatewayPrincipalCandidate::TrustedHeaders(trusted_headers));
    }

    match credentials.primary.as_ref()? {
        GatewayPrimaryCredential::ProviderApiKey { raw, carrier } => {
            Some(GatewayPrincipalCandidate::ApiKeyHash {
                key_hash: hash_api_key(raw),
                carrier: *carrier,
            })
        }
        GatewayPrimaryCredential::BearerToken { raw, carrier } => {
            Some(GatewayPrincipalCandidate::DeferredBearerToken {
                raw: raw.clone(),
                carrier: *carrier,
            })
        }
        GatewayPrimaryCredential::CookieHeader { raw, carrier } => {
            Some(GatewayPrincipalCandidate::DeferredCookieHeader {
                raw: raw.clone(),
                carrier: *carrier,
            })
        }
    }
}

#[cfg(test)]
mod tests;
