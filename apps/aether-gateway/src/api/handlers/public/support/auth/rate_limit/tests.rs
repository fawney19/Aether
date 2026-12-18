use super::*;
use sha2::Digest;

#[test]
fn rate_limit_keys_use_keyed_subject_digests_without_plaintext() {
    let secret = b"fixed-test-secret-with-at-least-32-bytes";
    let cases = [
        ("login", "ip", "203.0.113.42"),
        ("login", "identity", "target@example.com"),
        (
            "verify-email-challenge",
            "challenge",
            "target@example.com\0created-at\0code-hash",
        ),
    ];

    for (action, dimension, subject) in cases {
        let digest = digest_subject_with_key(secret, action, dimension, subject)
            .expect("fixed HMAC key should be accepted");
        let enumerable_digest = format!(
            "{:x}",
            Sha256::digest(format!("{dimension}\0{subject}").as_bytes())
        );
        let key = rate_limit_key_with_key(secret, action, dimension, subject, 60)
            .expect("fixed HMAC key should be accepted");

        assert_ne!(digest, enumerable_digest);
        assert!(key.contains(&format!("{{{digest}}}")));
        assert!(!key.contains(&enumerable_digest));
        for plaintext_part in subject.split('\0') {
            assert!(!key.contains(plaintext_part));
        }
    }
}

#[test]
fn rate_limit_subject_digest_is_domain_separated() {
    let secret = b"fixed-test-secret-with-at-least-32-bytes";
    let subject = "same-subject";
    let login_identity = digest_subject_with_key(secret, "login", "identity", subject)
        .expect("fixed HMAC key should be accepted");
    let register_identity = digest_subject_with_key(secret, "register", "identity", subject)
        .expect("fixed HMAC key should be accepted");
    let login_ip = digest_subject_with_key(secret, "login", "ip", subject)
        .expect("fixed HMAC key should be accepted");

    assert_ne!(login_identity, register_identity);
    assert_ne!(login_identity, login_ip);
}
