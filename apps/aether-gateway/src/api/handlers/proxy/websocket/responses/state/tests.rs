use super::{ContinuationResponseIds, MAX_CONNECTION_LOCAL_CONTINUATION_RESPONSE_IDS};

#[test]
fn continuation_ids_are_bounded_and_clear_with_the_chain() {
    let mut ids = ContinuationResponseIds::default();
    for index in 0..=MAX_CONNECTION_LOCAL_CONTINUATION_RESPONSE_IDS {
        ids.remember_connection_local(format!("resp_{index}").as_str());
    }

    assert!(!ids.contains("resp_0"));
    assert!(ids.contains("resp_1"));
    assert!(ids.contains(format!("resp_{MAX_CONNECTION_LOCAL_CONTINUATION_RESPONSE_IDS}").as_str()));
    assert_eq!(
        ids.connection_local.ids.len(),
        MAX_CONNECTION_LOCAL_CONTINUATION_RESPONSE_IDS
    );
    assert_eq!(
        ids.connection_local.insertion_order.len(),
        MAX_CONNECTION_LOCAL_CONTINUATION_RESPONSE_IDS
    );

    ids.forget_connection_local("resp_1");
    assert!(!ids.contains("resp_1"));
    assert_eq!(
        ids.connection_local.insertion_order.len(),
        MAX_CONNECTION_LOCAL_CONTINUATION_RESPONSE_IDS - 1
    );

    ids.clear();
    assert!(ids.connection_local.ids.is_empty());
    assert!(ids.connection_local.insertion_order.is_empty());
    assert!(ids.persisted.ids.is_empty());
    assert!(ids.persisted.insertion_order.is_empty());
}

#[test]
fn local_eviction_keeps_only_registered_persisted_ownership() {
    let mut ids = ContinuationResponseIds::default();
    ids.remember_connection_local("resp_store_false");
    ids.remember_connection_local("resp_store_true");
    ids.remember_persisted("resp_store_true");

    ids.forget_connection_local("resp_store_false");
    ids.forget_connection_local("resp_store_true");

    assert!(
        !ids.contains("resp_store_false"),
        "store=false has no persisted hydration fallback after local eviction"
    );
    assert!(
        ids.contains("resp_store_true"),
        "a registered store=true parent remains eligible for persisted hydration"
    );
}
