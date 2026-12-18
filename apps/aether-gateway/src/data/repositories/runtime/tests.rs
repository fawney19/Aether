use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aether_data_contracts::repository::billing::{
    BillingReadRepository, StoredBillingModelContext,
};
use aether_data_contracts::repository::global_models::{
    StoredAdminGlobalModel, StoredPublicGlobalModel, UpdateAdminGlobalModelRecord,
};
use aether_data_contracts::DataLayerError;
use aether_data_runtime::repository::global_models::InMemoryGlobalModelReadRepository;
use aether_data_runtime::repository::users::{InMemoryUserReadRepository, StoredUserExportRow};
use async_trait::async_trait;
use serde_json::json;
use tokio::sync::Barrier;

use super::{
    BillingModelContextCacheKey, BillingModelContextInflightRegistration, GatewayDataState,
};

struct SlowBillingContextRepository {
    calls: AtomicUsize,
    context: StoredBillingModelContext,
}

struct BlockedBillingContextRepository {
    calls: AtomicUsize,
    context: Mutex<StoredBillingModelContext>,
    first_read: Barrier,
    release_first_read: Barrier,
}

struct ConcurrentBillingContextRepository {
    calls: AtomicUsize,
    context: StoredBillingModelContext,
    entered: Barrier,
    release: Barrier,
}

#[async_trait]
impl BillingReadRepository for SlowBillingContextRepository {
    async fn find_model_context(
        &self,
        _provider_id: &str,
        _provider_api_key_id: Option<&str>,
        _global_model_name: &str,
    ) -> Result<Option<StoredBillingModelContext>, aether_data_contracts::DataLayerError> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        tokio::time::sleep(Duration::from_millis(25)).await;
        Ok(Some(self.context.clone()))
    }
}

#[async_trait]
impl BillingReadRepository for BlockedBillingContextRepository {
    async fn find_model_context(
        &self,
        _provider_id: &str,
        _provider_api_key_id: Option<&str>,
        _global_model_name: &str,
    ) -> Result<Option<StoredBillingModelContext>, aether_data_contracts::DataLayerError> {
        let call_index = self.calls.fetch_add(1, Ordering::AcqRel);
        let context = self
            .context
            .lock()
            .expect("mutable billing context lock")
            .clone();
        if call_index == 0 {
            self.first_read.wait().await;
            self.release_first_read.wait().await;
        }
        Ok(Some(context))
    }
}

#[async_trait]
impl BillingReadRepository for ConcurrentBillingContextRepository {
    async fn find_model_context(
        &self,
        _provider_id: &str,
        _provider_api_key_id: Option<&str>,
        _global_model_name: &str,
    ) -> Result<Option<StoredBillingModelContext>, DataLayerError> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        self.entered.wait().await;
        self.release.wait().await;
        Ok(Some(self.context.clone()))
    }
}

fn billing_context() -> StoredBillingModelContext {
    StoredBillingModelContext::new(
        "provider-1".to_string(),
        Some("pay_as_you_go".to_string()),
        Some("key-1".to_string()),
        None,
        None,
        "global-model-1".to_string(),
        "gpt-5".to_string(),
        None,
        Some(0.02),
        Some(json!({"tiers":[{"up_to":null,"input_price_per_1m":3.0,"output_price_per_1m":15.0}]})),
        Some("model-1".to_string()),
        Some("gpt-5-upstream".to_string()),
        None,
        None,
        None,
    )
    .expect("billing context should build")
}

fn billing_cache_key(global_model_name: impl Into<String>) -> BillingModelContextCacheKey {
    BillingModelContextCacheKey::ByGlobalModelName {
        provider_id: "provider-1".to_string(),
        provider_api_key_id: Some("key-1".to_string()),
        global_model_name: global_model_name.into(),
    }
}

#[tokio::test]
async fn billing_model_context_cancelled_leader_cannot_lose_follower_wakeup() {
    let state = GatewayDataState::default();
    let key = billing_cache_key("lost-wakeup");
    let leader = match state.register_billing_model_context_inflight(&key) {
        BillingModelContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let follower = match state.register_billing_model_context_inflight(&key) {
        BillingModelContextInflightRegistration::Follower(inflight_state) => inflight_state,
        _ => panic!("second registration should follow"),
    };

    // Complete before wait() is constructed or polled. A bare global
    // notify_waiters() broadcast loses this ordering.
    drop(leader);
    tokio::time::timeout(Duration::from_millis(100), follower.wait())
        .await
        .expect("cancelled flight must release an unpolled follower")
        .expect("leader cancellation should allow a retry");
    assert!(matches!(
        state.register_billing_model_context_inflight(&key),
        BillingModelContextInflightRegistration::Leader(_)
    ));
}

#[tokio::test]
async fn billing_model_context_failed_flight_fans_out_error() {
    let state = GatewayDataState::default();
    let key = billing_cache_key("failed-flight");
    let mut leader = match state.register_billing_model_context_inflight(&key) {
        BillingModelContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let followers = (0..2)
        .map(
            |_| match state.register_billing_model_context_inflight(&key) {
                BillingModelContextInflightRegistration::Follower(inflight_state) => inflight_state,
                _ => panic!("same-key registration should follow"),
            },
        )
        .collect::<Vec<_>>();

    leader.finish(Some(DataLayerError::Sql(
        "forced billing context load failure".to_string(),
    )));
    for follower in followers {
        let error = tokio::time::timeout(Duration::from_millis(100), follower.wait())
            .await
            .expect("failed flight should release every follower")
            .expect_err("follower should receive the leader failure");
        assert_eq!(
            error.to_string(),
            "sql error: forced billing context load failure"
        );
    }
    assert!(state
        .billing_model_context_cache
        .inflight
        .lock()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn billing_model_context_clear_wakes_old_follower_without_removing_replacement() {
    let state = GatewayDataState::default();
    let key = billing_cache_key("clear-replacement");
    let old_leader = match state.register_billing_model_context_inflight(&key) {
        BillingModelContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let old_follower = match state.register_billing_model_context_inflight(&key) {
        BillingModelContextInflightRegistration::Follower(inflight_state) => inflight_state,
        _ => panic!("second registration should follow"),
    };
    let old_epoch = old_leader.epoch();

    state.clear_billing_model_context_cache();
    let replacement_leader = match state.register_billing_model_context_inflight(&key) {
        BillingModelContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("clear should allow a replacement leader"),
    };
    let replacement_follower = match state.register_billing_model_context_inflight(&key) {
        BillingModelContextInflightRegistration::Follower(inflight_state) => inflight_state,
        _ => panic!("registration behind replacement should follow"),
    };
    assert_ne!(replacement_leader.epoch(), old_epoch);

    drop(old_leader);
    assert!(state
        .billing_model_context_cache
        .inflight
        .lock()
        .unwrap()
        .get(&key)
        .is_some_and(|current| std::sync::Arc::ptr_eq(
            current,
            &replacement_leader.inflight_state
        )));
    tokio::time::timeout(Duration::from_millis(100), old_follower.wait())
        .await
        .expect("clear should wake the invalidated flight")
        .expect("clear should allow an immediate retry");

    drop(replacement_leader);
    tokio::time::timeout(Duration::from_millis(100), replacement_follower.wait())
        .await
        .expect("old guard must not strand the replacement follower")
        .expect("replacement completion should succeed");
}

#[tokio::test]
async fn billing_model_context_timeout_expiration_allows_replacement() {
    let state = GatewayDataState::default();
    let key = billing_cache_key("timeout-replacement");
    let old_leader = match state.register_billing_model_context_inflight(&key) {
        BillingModelContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let old_follower = match state.register_billing_model_context_inflight(&key) {
        BillingModelContextInflightRegistration::Follower(inflight_state) => inflight_state,
        _ => panic!("second registration should follow"),
    };

    state.expire_billing_model_context_inflight(&key, &old_follower);
    old_follower
        .wait()
        .await
        .expect("expired flight should permit a retry");
    let replacement_leader = match state.register_billing_model_context_inflight(&key) {
        BillingModelContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("timeout should allow a replacement leader"),
    };
    drop(old_leader);
    assert!(state
        .billing_model_context_cache
        .inflight
        .lock()
        .unwrap()
        .get(&key)
        .is_some_and(|current| std::sync::Arc::ptr_eq(
            current,
            &replacement_leader.inflight_state
        )));
}

#[test]
fn billing_model_context_expired_leader_cannot_publish_over_replacement() {
    let state = GatewayDataState::default();
    let key = billing_cache_key("timeout-publication-replacement");
    let old_leader = match state.register_billing_model_context_inflight(&key) {
        BillingModelContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("first registration should lead"),
    };
    let old_flight = std::sync::Arc::clone(&old_leader.inflight_state);
    let load_epoch = old_leader.epoch();
    state.expire_billing_model_context_inflight(&key, &old_flight);
    let replacement = match state.register_billing_model_context_inflight(&key) {
        BillingModelContextInflightRegistration::Leader(guard) => guard,
        _ => panic!("expiration should allow a replacement leader"),
    };
    assert_eq!(replacement.epoch(), load_epoch);

    let mut fresh = billing_context();
    fresh.default_price_per_request = Some(2.0);
    state.remember_billing_model_context(
        key.clone(),
        Some(fresh),
        replacement.epoch(),
        &replacement.inflight_state,
    );

    let mut stale = billing_context();
    stale.default_price_per_request = Some(1.0);
    state.remember_billing_model_context(key.clone(), Some(stale), load_epoch, &old_flight);

    let cached = state
        .cached_billing_model_context(&key)
        .expect("replacement should publish")
        .expect("billing context should exist");
    assert_eq!(cached.default_price_per_request, Some(2.0));
}

#[test]
fn billing_model_context_inflight_limit_rejects_only_new_keys() {
    let state = GatewayDataState::default();
    let mut leaders =
        Vec::with_capacity(GatewayDataState::BILLING_MODEL_CONTEXT_CACHE_MAX_INFLIGHT);
    for index in 0..GatewayDataState::BILLING_MODEL_CONTEXT_CACHE_MAX_INFLIGHT {
        let key = billing_cache_key(format!("model-{index}"));
        match state.register_billing_model_context_inflight(&key) {
            BillingModelContextInflightRegistration::Leader(guard) => leaders.push(guard),
            _ => panic!("unique key below the hard limit should lead"),
        }
    }

    assert!(matches!(
        state.register_billing_model_context_inflight(&billing_cache_key("overflow")),
        BillingModelContextInflightRegistration::Saturated
    ));
    assert!(matches!(
        state.register_billing_model_context_inflight(&billing_cache_key("model-0")),
        BillingModelContextInflightRegistration::Follower(_)
    ));
    assert_eq!(
        state
            .billing_model_context_cache
            .inflight
            .lock()
            .unwrap()
            .len(),
        GatewayDataState::BILLING_MODEL_CONTEXT_CACHE_MAX_INFLIGHT
    );

    drop(leaders);
    assert!(state
        .billing_model_context_cache
        .inflight
        .lock()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn billing_model_context_different_keys_load_concurrently() {
    let repository = Arc::new(ConcurrentBillingContextRepository {
        calls: AtomicUsize::new(0),
        context: billing_context(),
        entered: Barrier::new(3),
        release: Barrier::new(3),
    });
    let state = Arc::new(GatewayDataState::with_billing_reader_for_tests(
        repository.clone(),
    ));
    let task_a = {
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            state
                .find_billing_model_context("provider-1", Some("key-1"), "model-a")
                .await
        })
    };
    let task_b = {
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            state
                .find_billing_model_context("provider-1", Some("key-1"), "model-b")
                .await
        })
    };

    tokio::time::timeout(Duration::from_secs(1), repository.entered.wait())
        .await
        .expect("different cache keys should enter the repository concurrently");
    assert_eq!(repository.calls.load(Ordering::Acquire), 2);
    repository.release.wait().await;
    task_a
        .await
        .expect("first lookup should join")
        .expect("first lookup should succeed");
    task_b
        .await
        .expect("second lookup should join")
        .expect("second lookup should succeed");
}

#[tokio::test]
async fn billing_model_context_cache_coalesces_concurrent_loads() {
    let repository = Arc::new(SlowBillingContextRepository {
        calls: AtomicUsize::new(0),
        context: billing_context(),
    });
    let state = Arc::new(GatewayDataState::with_billing_reader_for_tests(
        repository.clone(),
    ));
    let mut tasks = Vec::new();

    for _ in 0..16 {
        let state = Arc::clone(&state);
        tasks.push(tokio::spawn(async move {
            state
                .find_billing_model_context("provider-1", Some("key-1"), "gpt-5")
                .await
                .expect("billing context lookup should succeed")
                .expect("billing context should exist");
        }));
    }

    for task in tasks {
        task.await.expect("lookup task should complete");
    }

    assert_eq!(repository.calls.load(Ordering::Acquire), 1);
}

#[tokio::test]
async fn global_model_price_update_invalidates_inflight_billing_context_cache() {
    let mut initial_context = billing_context();
    initial_context.default_price_per_request = None;
    initial_context.default_tiered_pricing = None;
    let repository = Arc::new(BlockedBillingContextRepository {
        calls: AtomicUsize::new(0),
        context: Mutex::new(initial_context),
        first_read: Barrier::new(2),
        release_first_read: Barrier::new(2),
    });
    let mut state = GatewayDataState::with_billing_reader_for_tests(repository.clone());
    let stored_global_model = StoredAdminGlobalModel::new(
        "global-model-1".to_string(),
        "gpt-5".to_string(),
        "GPT-5".to_string(),
        true,
        None,
        None,
        None,
        None,
        1,
        1,
        0,
        Some(1_711_000_000),
        Some(1_711_000_000),
    )
    .expect("stored global model should build");
    state.global_model_writer = Some(Arc::new(
        InMemoryGlobalModelReadRepository::seed(Vec::<StoredPublicGlobalModel>::new())
            .with_admin_global_models([stored_global_model]),
    ));
    let state = Arc::new(state);
    let lookup_state = Arc::clone(&state);
    let stale_lookup = tokio::spawn(async move {
        lookup_state
            .find_billing_model_context("provider-1", Some("key-1"), "gpt-5")
            .await
    });
    repository.first_read.wait().await;

    let updated_pricing =
        json!({"tiers":[{"up_to":null,"input_price_per_1m":3.0,"output_price_per_1m":15.0}]});
    let update = UpdateAdminGlobalModelRecord::new(
        "global-model-1".to_string(),
        "GPT-5".to_string(),
        true,
        None,
        Some(updated_pricing.clone()),
        None,
        None,
    )
    .expect("global model update should build");
    repository
        .context
        .lock()
        .expect("mutable billing context lock")
        .default_tiered_pricing = Some(updated_pricing.clone());
    state
        .update_admin_global_model(&update)
        .await
        .expect("global model price update should succeed");
    repository.release_first_read.wait().await;

    let before = stale_lookup
        .await
        .expect("initial billing lookup task should complete")
        .expect("initial billing lookup should succeed")
        .expect("initial billing context should exist");
    assert_eq!(before.default_tiered_pricing, None);
    assert_eq!(repository.calls.load(Ordering::Acquire), 1);

    let after = state
        .find_billing_model_context("provider-1", Some("key-1"), "gpt-5")
        .await
        .expect("updated billing lookup should succeed")
        .expect("updated billing context should exist");
    assert_eq!(after.default_tiered_pricing, Some(updated_pricing));
    assert_eq!(repository.calls.load(Ordering::Acquire), 2);
}

#[tokio::test]
async fn lists_non_admin_export_users_from_user_reader() {
    let repository = Arc::new(InMemoryUserReadRepository::seed_export_users(vec![
        StoredUserExportRow::new(
            "user-1".to_string(),
            Some("alice@example.com".to_string()),
            true,
            "alice".to_string(),
            Some("hash".to_string()),
            "user".to_string(),
            "local".to_string(),
            Some(serde_json::json!(["openai"])),
            Some(serde_json::json!(["openai:chat"])),
            Some(serde_json::json!(["gpt-4.1"])),
            Some(60),
            Some(serde_json::json!({"gpt-4.1": {"cache_1h": true}})),
            true,
        )
        .expect("user export row should build"),
    ]));
    let state = GatewayDataState::with_user_reader_for_tests(repository);

    let rows = state
        .list_non_admin_export_users()
        .await
        .expect("export users should succeed");

    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].username, "alice");
    assert!(rows[0].email_verified);
    assert_eq!(rows[0].password_hash.as_deref(), Some("hash"));
    assert_eq!(rows[0].allowed_models, Some(vec!["gpt-4.1".to_string()]));
    assert_eq!(
        rows[0].model_capability_settings,
        Some(serde_json::json!({"gpt-4.1": {"cache_1h": true}}))
    );
}
