use super::keys::{pool_cooldown_index_key, pool_cooldown_key, pool_cost_key};
use aether_runtime_state::RuntimeState;

pub async fn clear_admin_provider_pool_cooldown(
    runtime: &RuntimeState,
    provider_id: &str,
    key_id: &str,
) {
    let _ = runtime
        .kv_delete(&pool_cooldown_key(provider_id, key_id))
        .await;
    let _ = runtime
        .set_remove(&pool_cooldown_index_key(provider_id), key_id)
        .await;
}

pub async fn reset_admin_provider_pool_cost(
    runtime: &RuntimeState,
    provider_id: &str,
    key_id: &str,
) {
    let _ = runtime
        .score_remove_by_score(&pool_cost_key(provider_id, key_id), f64::INFINITY)
        .await;
}
