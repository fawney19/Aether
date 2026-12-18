use super::pool_sticky_key;

#[test]
fn sticky_key_does_not_expose_client_session_identifier() {
    let session_token = "customer@example.test/private-conversation";
    let key = pool_sticky_key("provider-a", session_token);

    assert_eq!(key.len(), "ap:provider-a:sticky:v1:".len() + 64);
    assert!(!key.contains(session_token));
    assert_eq!(key, pool_sticky_key("provider-a", session_token));
    assert_ne!(key, pool_sticky_key("provider-b", session_token));
}
