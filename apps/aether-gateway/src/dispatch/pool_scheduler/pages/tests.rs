use super::*;

#[test]
fn routing_index_resolves_priorities_once_and_preserves_id_order() {
    let mut overlay = RankingOverlay::default();
    assert!(RoutingKeys::new(&overlay, "openai:chat").is_none());
    overlay.allowed_keys = ["b", "a", "b", "c"].map(String::from).to_vec();
    overlay.key_priority_overrides = BTreeMap::from([("b".into(), 5), ("a".into(), 7)]);
    overlay.insert_key_priority_override_for_format("openai:chat", "b".into(), 1);
    let routing = RoutingKeys::new(&overlay, " OpenAI:Chat ").unwrap();
    assert_eq!(routing.ids, ["b", "a", "c"]);
    assert_eq!(routing.priority("b", 10), 1);
    assert_eq!(routing.priority("a", 10), 7);
    assert_eq!(routing.priority("c", 10), 10);
    assert!(!routing.priorities.contains_key("excluded"));
}
