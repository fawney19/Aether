use super::*;
use aether_data_contracts::repository::provider_catalog::ProviderCatalogWriteRepository;
use aether_data_runtime::repository::provider_catalog::InMemoryProviderCatalogReadRepository;

fn cache() -> CachedProviderCatalogReadRepository {
    CachedProviderCatalogReadRepository::new(Arc::new(InMemoryProviderCatalogReadRepository::seed(
        Vec::new(),
        Vec::new(),
        Vec::new(),
    )))
}

fn provider(id: &str) -> StoredProviderCatalogProvider {
    StoredProviderCatalogProvider::new(id.to_string(), id.to_string(), None, "openai".to_string())
        .expect("provider should be valid")
}

#[tokio::test]
async fn provider_catalog_strong_key_read_bypasses_fresh_cached_generation() {
    let old_metadata = serde_json::json!({
        "codex": {"credential_generation": "old"}
    });
    let mut key = StoredProviderCatalogKey::new(
        "key-1".to_string(),
        "provider-1".to_string(),
        "key-1".to_string(),
        "oauth".to_string(),
        None,
        true,
    )
    .expect("key should be valid");
    key.upstream_metadata = Some(old_metadata.clone());
    let inner = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider("provider-1")],
        Vec::new(),
        vec![key],
    ));
    let cache = CachedProviderCatalogReadRepository::new(inner.clone());
    let key_ids = vec!["key-1".to_string()];

    let first = cache
        .list_keys_by_ids(&key_ids)
        .await
        .expect("initial key read should succeed");
    assert_eq!(first[0].upstream_metadata.as_ref(), Some(&old_metadata));

    let new_metadata = serde_json::json!({
        "codex": {"credential_generation": "new"}
    });
    assert!(inner
        .upsert_key_upstream_metadata_namespace("key-1", "codex", &new_metadata["codex"], None,)
        .await
        .expect("inner metadata update should succeed"));

    let cached = cache
        .list_keys_by_ids(&key_ids)
        .await
        .expect("cached key read should succeed");
    assert_eq!(cached[0].upstream_metadata.as_ref(), Some(&old_metadata));
    let strong = cache
        .list_keys_by_ids_strong(&key_ids)
        .await
        .expect("strong key read should succeed");
    assert_eq!(strong[0].upstream_metadata.as_ref(), Some(&new_metadata));
}

fn catalog_key(id: &str, name: &str) -> StoredProviderCatalogKey {
    StoredProviderCatalogKey::new(
        id.into(),
        "p".into(),
        name.into(),
        "api_key".into(),
        None,
        true,
    )
    .unwrap()
}

#[tokio::test]
async fn pool_page_fetches_one_lazy_batch_and_respects_invalidations() {
    use crate::data::GatewayDataState;
    let ids = ["a".to_string(), "b".to_string()];
    let inner = Arc::new(InMemoryProviderCatalogReadRepository::seed(
        vec![provider("p")],
        Vec::new(),
        vec![
            catalog_key("a", "first"),
            catalog_key("b", "second"),
            catalog_key("c", "outside"),
        ],
    ));
    let cache = CachedProviderCatalogReadRepository::new(inner.clone());
    let other = CachedProviderCatalogReadRepository::new(Arc::new(
        InMemoryProviderCatalogReadRepository::seed(
            vec![provider("p")],
            Vec::new(),
            vec![catalog_key("a", "independent")],
        ),
    ));
    GatewayDataState::with_pool_catalog_page(ids.to_vec(), async {
        assert_eq!(cache.entries.len(), 0);
        let (a, b) = tokio::join!(
            cache.list_keys_by_ids(&ids[..1]),
            cache.list_keys_by_ids(&ids[1..])
        );
        assert_eq!(a.unwrap()[0].name, "first");
        assert_eq!(b.unwrap()[0].name, "second");
        assert_eq!(cache.entries.len(), 1);
        assert!(cache.entries.contains_fresh(
            &ProviderCatalogCacheKey::KeysByIds(ids.to_vec()),
            PROVIDER_CATALOG_CACHE_TTL
        ));
        assert_eq!(
            other.list_keys_by_ids(&ids[..1]).await.unwrap()[0].name,
            "independent"
        );
        assert_eq!(
            cache.list_keys_by_ids(&["c".into()]).await.unwrap()[0].name,
            "outside"
        );

        let updated = serde_json::json!({"revision": 2});
        assert!(inner
            .upsert_key_upstream_metadata_namespace("a", "test", &updated, None)
            .await
            .unwrap());
        let fresh =
            GatewayDataState::with_fresh_provider_catalog(cache.list_keys_by_ids(&ids[..1]))
                .await
                .unwrap();
        assert_eq!(
            fresh[0].upstream_metadata.as_ref().unwrap()["test"],
            updated
        );
        let strong = cache.list_keys_by_ids_strong(&ids[..1]).await.unwrap();
        assert_eq!(strong[0].upstream_metadata, fresh[0].upstream_metadata);
        cache.clear_local_cache();
        assert_eq!(
            cache.list_keys_by_ids(&ids[..1]).await.unwrap()[0].upstream_metadata,
            fresh[0].upstream_metadata
        );
    })
    .await;
    assert!(POOL_PAGE.try_with(|_| ()).is_err());
}

#[tokio::test]
async fn pool_page_fetches_no_records_for_hot_transports_and_skips_oversized_batches() {
    use crate::data::GatewayDataState;
    let ids = ["a".to_string(), "b".to_string()];
    GatewayDataState::with_pool_catalog_page(ids.to_vec(), async {
        POOL_PAGE.with(|page| assert!(!page.records.initialized()));
    })
    .await;
    for n in [
        0,
        1,
        aether_scheduling_dispatch::DEFAULT_POOL_PAGE_SIZE as usize + 1,
    ] {
        GatewayDataState::with_pool_catalog_page(vec!["a".to_string(); n], async {
            assert!(POOL_PAGE.try_with(|_| ()).is_err());
        })
        .await;
    }
}

#[tokio::test]
async fn provider_catalog_follower_observes_completion_before_first_poll() {
    let cache = cache();
    let key = ProviderCatalogCacheKey::Providers { active_only: false };
    let mut leader = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let follower = match cache.register_inflight(&key) {
        InflightRegistration::Follower(state) => state,
        _ => panic!("second registration should follow"),
    };

    leader.finish(ProviderCatalogInflightCompletion::Loaded(
        ProviderCatalogCacheValue::Providers(Vec::new()),
    ));
    tokio::time::timeout(Duration::from_millis(100), follower.wait())
        .await
        .expect("completion before the first poll must release the follower");
    assert!(matches!(
        cache.follower_completion(&follower),
        Some(ProviderCatalogInflightCompletion::Loaded(_))
    ));
}

#[tokio::test]
async fn provider_catalog_follower_receives_leader_failure() {
    let cache = cache();
    let key = ProviderCatalogCacheKey::Providers { active_only: false };
    let mut leader = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let follower = match cache.register_inflight(&key) {
        InflightRegistration::Follower(state) => state,
        _ => panic!("second registration should follow"),
    };

    leader.finish(ProviderCatalogInflightCompletion::Failed(
        DataLayerError::Sql("forced provider catalog failure".to_string()),
    ));
    tokio::time::timeout(Duration::from_millis(100), follower.wait())
        .await
        .expect("failed load must release the follower");
    let Some(ProviderCatalogInflightCompletion::Failed(error)) =
        cache.follower_completion(&follower)
    else {
        panic!("follower should observe the failed completion");
    };
    assert_eq!(
        error.to_string(),
        "sql error: forced provider catalog failure"
    );
}

#[test]
fn provider_catalog_old_guard_cannot_remove_replacement_after_clear() {
    let cache = cache();
    let key = ProviderCatalogCacheKey::Providers { active_only: false };
    let old_leader = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };

    cache.clear();
    let replacement = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("clear should admit a replacement"),
    };
    drop(old_leader);
    assert!(matches!(
        cache.register_inflight(&key),
        InflightRegistration::Follower(_)
    ));
    drop(replacement);
}

#[test]
fn provider_catalog_old_flight_after_clear_cannot_overwrite_replacement() {
    let cache = cache();
    let key = ProviderCatalogCacheKey::Providers { active_only: false };
    let mut old_leader = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };

    cache.clear();
    let mut replacement = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("clear should admit a replacement"),
    };
    replacement.finish_loaded(ProviderCatalogCacheValue::Providers(vec![provider(
        "fresh",
    )]));
    old_leader.finish_loaded(ProviderCatalogCacheValue::Providers(vec![provider(
        "stale",
    )]));

    let Some(ProviderCatalogCacheValue::Providers(cached)) =
        cache.entries.get_fresh(&key, PROVIDER_CATALOG_CACHE_TTL)
    else {
        panic!("replacement value should remain cached");
    };
    assert_eq!(cached[0].id, "fresh");
}

#[test]
fn provider_catalog_capacity_full_cancelled_follower_can_retry_after_repeated_clear() {
    let cache = cache();
    let key = ProviderCatalogCacheKey::Providers { active_only: false };
    let mut active = Vec::with_capacity(PROVIDER_CATALOG_CACHE_MAX_INFLIGHT);

    for _ in 0..PROVIDER_CATALOG_CACHE_MAX_INFLIGHT - 1 {
        let leader = match cache.register_inflight(&key) {
            InflightRegistration::Leader(guard) => guard,
            _ => panic!("each available permit should admit one leader"),
        };
        active.push(leader);
        cache.clear();
    }

    let current = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("the final available permit should admit a leader"),
    };
    let follower = match cache.register_inflight(&key) {
        InflightRegistration::Follower(state) => state,
        _ => panic!("the same-key request should follow at full capacity"),
    };
    assert_eq!(cache.admission.available_permits(), 0);
    assert!(matches!(
        cache.register_inflight(&ProviderCatalogCacheKey::Providers { active_only: true }),
        InflightRegistration::Saturated
    ));

    drop(current);
    assert!(matches!(
        cache.follower_completion(&follower),
        Some(ProviderCatalogInflightCompletion::Cancelled)
    ));
    let mut replacement = match cache.register_inflight(&key) {
        InflightRegistration::Leader(guard) => guard,
        _ => panic!("cancelled follower retry should use the released permit"),
    };
    replacement.finish(ProviderCatalogInflightCompletion::Cancelled);
    assert_eq!(cache.admission.available_permits(), 1);
}
