use super::*;

#[test]
fn auth_email_runtime_keys_are_keyed_and_contain_no_plaintext_identifiers() {
    let email = "Alice+security@example.com";
    let token = "verification-token-security-test";
    let pending = auth_email_verification_key(email).expect("pending key should build");
    let proof = auth_email_registration_proof_key(email, token).expect("proof key should build");

    for key in [&pending, &proof] {
        assert!(!key.to_ascii_lowercase().contains("alice"));
        assert!(!key.contains("example.com"));
        assert!(!key.contains(token));
    }
    let plain_email_hash = format!("{:x}", Sha256::digest(email.to_ascii_lowercase()));
    assert!(!pending.contains(&plain_email_hash));
    assert_ne!(pending, proof);
}

#[tokio::test]
async fn auth_email_challenges_and_registration_proofs_are_consumed_once_concurrently() {
    let state = AppState::new().expect("app state should build");
    let email = "atomic@example.com";
    let token = "atomic-verification-token";
    store_auth_email_verification_code(&state, email, "123456", token, chrono::Utc::now(), 300)
        .await
        .expect("challenge should store");

    let (first_challenge, second_challenge) = tokio::join!(
        consume_auth_email_verification_code(&state, email),
        consume_auth_email_verification_code(&state, email)
    );
    assert_eq!(
        [first_challenge, second_challenge]
            .into_iter()
            .filter(|result| result.as_ref().is_ok_and(Option::is_some))
            .count(),
        1
    );

    mark_auth_email_verified(&state, email, token)
        .await
        .expect("proof should store");
    let (first_proof, second_proof) = tokio::join!(
        consume_auth_email_registration_proof(&state, email, token),
        consume_auth_email_registration_proof(&state, email, token)
    );
    assert_eq!(
        [first_proof, second_proof]
            .into_iter()
            .filter(|result| result.as_ref().is_ok_and(|consumed| *consumed))
            .count(),
        1
    );
}
