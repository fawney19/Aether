use super::*;
#[test]
fn personal_scope_comes_only_from_the_route() {
    let scope = Scope::Personal("alice".into());
    let base = "date=2025-01-01&timezone=Asia%2FShanghai";
    let query = parse(Some(base), scope.clone(), false).unwrap();
    assert_eq!(query.scope, scope);
    for extra in [
        "user_id=bob",
        "group_by=provider",
        "scope=installation",
        "timezone=UTC",
        "credential_owner_id=bob",
    ] {
        assert!(parse(Some(&format!("{base}&{extra}")), scope.clone(), false).is_err());
    }
    assert!(parse(Some(base), scope, true).is_err());
}
#[test]
fn labels_must_be_explicit_even_when_clearing_them() {
    assert!(serde_json::from_str::<Assignment>(r#"{"api_key_id":"id","project":"team"}"#).is_err());
    let cleared = serde_json::from_str::<Assignment>(
        r#"{"api_key_id":"id","project":null,"department":null}"#,
    )
    .unwrap();
    cleared.validate().unwrap();
}

#[test]
fn missing_amount_cannot_clear_a_budget() {
    for body in [
        r#"{"month":"2025-01"}"#,
        r#"{"month":"2025-01","amount":12.5}"#,
        r#"{"month":"2025-01","amount":"1","owner_id":"u2"}"#,
    ] {
        assert!(parse_budget(Scope::Installation, body.as_bytes()).is_err());
    }
    let change =
        parse_budget(Scope::Installation, br#"{"month":"2025-01","amount":null}"#).unwrap();
    assert!(change.amount.is_none());
}
