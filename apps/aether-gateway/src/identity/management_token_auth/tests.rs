use super::{
    extract_unique_management_token_bearer, ManagementTokenAuthError, VerifiedManagementTokenHash,
};
use axum::http::{header, HeaderMap, HeaderValue};

#[test]
fn extracts_one_case_insensitive_bearer_value() {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_static("bEaReR ae-valid-token"),
    );
    assert_eq!(
        extract_unique_management_token_bearer(&headers),
        Ok("ae-valid-token")
    );
}

#[test]
fn rejects_duplicate_or_ambiguous_authorization() {
    let mut headers = HeaderMap::new();
    headers.append(
        header::AUTHORIZATION,
        HeaderValue::from_static("Bearer ae-first"),
    );
    headers.append(
        header::AUTHORIZATION,
        HeaderValue::from_static("Bearer ae-second"),
    );
    assert_eq!(
        extract_unique_management_token_bearer(&headers),
        Err(ManagementTokenAuthError::Invalid)
    );

    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_static("Bearer ae-valid extra"),
    );
    assert_eq!(
        extract_unique_management_token_bearer(&headers),
        Err(ManagementTokenAuthError::Invalid)
    );
}

#[test]
fn verified_management_token_hash_debug_is_redacted() {
    let hash = VerifiedManagementTokenHash::new("credential-equivalent-hash".to_string());
    let rendered = format!("{hash:?}");
    assert!(rendered.contains("[REDACTED]"));
    assert!(!rendered.contains("credential-equivalent-hash"));
}
