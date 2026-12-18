//! Exercise the migrated schema with the real repositories in a single-session
//! pool. PostgreSQL can reuse a generic plan for these prepared statements.
use super::{prepare_and_apply_clean_postgres_database, ManagedPostgresServer};
use aether_data_adapters_postgres::{
    PostgresPoolMemberScoreRepository, SqlxMinimalCandidateSelectionReadRepository,
};
use aether_data_contracts::repository::{
    candidate_selection::{
        StoredMinimalCandidateSelectionRow, StoredPoolKeyCandidateOrder as Order,
        StoredPoolKeyCandidateRowsByKeyIdsQuery, StoredPoolKeyCandidateRowsQuery,
    },
    pool_scores::{
        ListRankedPoolMembersQuery, PoolMemberHardState, PoolMemberProbeStatus,
        PoolScoreReadRepository, RankedPoolMember,
    },
};
use sqlx::postgres::PgPoolOptions;

fn ids(rows: Vec<StoredMinimalCandidateSelectionRow>) -> Vec<String> {
    rows.into_iter().map(|r| r.key_id).collect()
}

fn page(order: Order, offset: u32, limit: u32) -> StoredPoolKeyCandidateRowsQuery {
    StoredPoolKeyCandidateRowsQuery {
        api_format: "openai:chat".into(),
        provider_id: "p".into(),
        endpoint_id: "e".into(),
        model_id: "m".into(),
        selected_provider_model_name: "model".into(),
        order,
        offset,
        limit,
    }
}

#[tokio::test]
async fn pool_scheduling_preserves_scope_order_wrap_and_updates() {
    let Some(server) = ManagedPostgresServer::try_start().await.unwrap() else {
        return;
    };
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(server.database_url())
        .await
        .unwrap();
    prepare_and_apply_clean_postgres_database(&pool).await;
    sqlx::raw_sql(r#"
        SET plan_cache_mode=force_generic_plan;
        INSERT INTO providers(id,name,provider_type,config)
        VALUES ('p','main','custom','{"pool_advanced":{}}'), ('p2','other','custom','{}');
        INSERT INTO provider_endpoints(id,provider_id,base_url,api_format,api_family,endpoint_kind)
        VALUES ('e','p','https://example.invalid','openai:chat','openai','chat'),
               ('e2','p2','https://example.invalid','openai:chat','openai','chat');
        INSERT INTO global_models(id,name) VALUES ('g','model');
        INSERT INTO models(id,provider_id,global_model_id,provider_model_name) VALUES ('m','p','g','model');
        INSERT INTO provider_api_keys(id,name,provider_id,is_active,auth_type,api_formats,total_tokens,
                                      total_cost_usd,last_used_at,internal_priority)
        VALUES ('a','A','p',true,'api_key',null,0,0,null,2),
               ('b','B','p',true,'api_key','[" OpenAI:Chat "]',0,0,'2026-03-01',2),
               ('c','C','p',true,'api_key',null,0,0,'2026-03-01',1),
               ('d','D','p',true,'api_key',null,0,0,'2026-03-01',2),
               ('e','E','p',true,'api_key',null,0,0,'2026-02-01',2),
               ('f','F','p',true,'api_key','["test:other", " OpenAI:Chat "]',0,0,null,1),
               ('other','other','p2',true,'api_key',null,0,0,null,0),
               ('off','off','p',false,'api_key',null,0,0,null,0),
               ('none','none','p',true,'api_key','[]',0,0,null,0),
               ('multi','multi','p',true,'api_key','["test:other", "openai:image"]',0,0,null,0),
               ('format','format','p',true,'api_key','["other"]',0,0,null,0),
               ('auth','auth','p',true,'oauth',null,0,0,null,0);
        INSERT INTO pool_member_scores(id,pool_kind,pool_id,member_kind,member_id,capability,
           scope_kind,score,hard_state,score_reason,last_ranked_at,updated_at)
        SELECT id,'provider_key_pool','p','provider_api_key',id,'account','account',100,
          CASE WHEN id='a' THEN 'cooldown' WHEN id='c' THEN 'unknown' ELSE 'available' END,
          '{}'::jsonb, CASE WHEN id='d' THEN NULL WHEN id='e' THEN 10 ELSE 11 END,12
        FROM provider_api_keys WHERE id IN ('a','b','c','d','e','f');
    "#).execute(&pool).await.unwrap();

    let repo = SqlxMinimalCandidateSelectionReadRepository::new(pool.clone());
    let ring: Vec<String> = sqlx::query_scalar(
        r#"SELECT id::text FROM provider_api_keys WHERE id IN ('a','b','c','d','e','f')
           ORDER BY md5(id::text) COLLATE "C",id"#,
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let mut tests = vec![
        (Order::InternalPriority, "cfabde".to_string()),
        (Order::Lru, "faecbd".to_string()),
        (Order::CacheAffinity, "cbdefa".to_string()),
        (Order::SingleAccount, "cfbdea".to_string()),
    ];
    // Every key serves once as an exact boundary, including the final key.
    for (start, seed) in ring.iter().enumerate() {
        let mut rotated = ring.clone();
        rotated.rotate_left(start);
        tests.push((Order::LoadBalance { seed: seed.clone() }, rotated.concat()));
    }
    for (order, expected) in tests {
        for (offset, limit) in [(0, 16), (0, 2), (2, 2), (4, 3), (5, 1), (6, 1), (10, 4)] {
            let keys = ids(repo
                .list_pool_key_rows_for_group(&page(order.clone(), offset, limit))
                .await
                .unwrap());
            assert_eq!(
                keys.concat(),
                expected
                    .chars()
                    .skip(offset as usize)
                    .take(limit as usize)
                    .collect::<String>(),
                "{order:?} offset {offset} limit {limit}"
            );
        }
    }
    // Every possible first key, including a page boundary exactly at wrap,
    // must give the same traversal in both directions of the range split.
    for seed in &ring {
        let mut order = Order::LoadBalance { seed: seed.clone() };
        let full = ids(repo
            .list_pool_key_rows_for_group(&page(order.clone(), 0, 10))
            .await
            .unwrap());
        let mut seen = Vec::new();
        for _ in 0..=full.len() {
            let part = ids(repo
                .list_pool_key_rows_for_group(&page(order, 0, 1))
                .await
                .unwrap());
            let Some(last) = part.last() else {
                break;
            };
            order = Order::LoadBalanceAfter {
                seed: seed.clone(),
                after_key_id: last.clone(),
            };
            seen.extend(part);
        }
        assert_eq!(seen, full, "exclusive continuation for seed {seed}");
    }

    let by_id = StoredPoolKeyCandidateRowsByKeyIdsQuery {
        api_format: "openai:chat".into(),
        provider_id: "p".into(),
        endpoint_id: "e".into(),
        model_id: "m".into(),
        selected_provider_model_name: "model".into(),
        key_ids: ["d", "other", "off", "format", "auth", "b", "a"]
            .map(String::from)
            .to_vec(),
    };
    assert_eq!(
        ids(repo
            .list_pool_key_rows_for_group_key_ids(&by_id)
            .await
            .unwrap()),
        ["d", "b", "a"]
    );
    let mut wrong = page(Order::Lru, 0, 2);
    wrong.endpoint_id = "e2".into();
    assert!(repo
        .list_pool_key_rows_for_group(&wrong)
        .await
        .unwrap()
        .is_empty());
    sqlx::query("UPDATE provider_api_keys SET is_active=false WHERE id='d'")
        .execute(&pool)
        .await
        .unwrap();
    let refreshed = ids(repo
        .list_pool_key_rows_for_group(&page(Order::LoadBalance { seed: "d".into() }, 0, 20))
        .await
        .unwrap());
    assert_eq!(refreshed.len(), 5);
    assert!(!refreshed.iter().any(|v| v == "d"));

    let after_removed = ids(repo
        .list_pool_key_rows_for_group(&page(
            Order::LoadBalanceAfter {
                seed: "d".into(),
                after_key_id: "d".into(),
            },
            0,
            20,
        ))
        .await
        .unwrap());
    assert_eq!(
        after_removed, refreshed,
        "a deleted boundary must not skip its successor"
    );

    let ranking = PostgresPoolMemberScoreRepository::new(pool.clone());
    sqlx::query("UPDATE pool_member_scores SET last_scheduled_at = 12345, score_reason = jsonb_build_object('detail', repeat('x', 8192)) WHERE member_id = 'c'")
        .execute(&pool).await.unwrap();
    let mut ranked = ListRankedPoolMembersQuery {
        pool_kind: "provider_key_pool".into(),
        pool_id: "p".into(),
        capability: "account".into(),
        scope_kind: "account".into(),
        scope_id: None,
        hard_states: vec![PoolMemberHardState::Available, PoolMemberHardState::Unknown],
        probe_statuses: None,
        limit: 10,
        offset: 0,
    };
    for _ in 0..2 {
        let result = ranking.list_ranked_pool_members(&ranked).await.unwrap();
        assert_eq!(
            result
                .iter()
                .map(|s| s.member_id.as_str())
                .collect::<Vec<_>>(),
            ["b", "c", "f", "e", "d"]
        );
        let page = ranking.list_ranked_pool_candidates(&ranked).await.unwrap();
        assert_eq!(page[1].last_scheduled_at, Some(12345));
        assert_eq!(
            page,
            result
                .into_iter()
                .map(RankedPoolMember::from)
                .collect::<Vec<_>>()
        );
        ranked.hard_states.reverse();
    }
    let partial = ListRankedPoolMembersQuery {
        offset: 1,
        limit: 2,
        ..ranked.clone()
    };
    let projected = ranking.list_ranked_pool_candidates(&partial).await.unwrap();
    assert_eq!(projected[0].member_id, "c");
    assert_eq!(projected[1].member_id, "f");
    assert_eq!(projected.len(), 2);
    ranked.probe_statuses = Some(vec![PoolMemberProbeStatus::Ok]);
    assert!(ranking
        .list_ranked_pool_candidates(&ranked)
        .await
        .unwrap()
        .is_empty());
    assert!(ranking
        .list_ranked_pool_members(&ranked)
        .await
        .unwrap()
        .is_empty());
    ranked.probe_statuses = None;
    ranked.hard_states = vec![PoolMemberHardState::Cooldown];
    assert_eq!(
        ranking.list_ranked_pool_members(&ranked).await.unwrap()[0].member_id,
        "a"
    );
    ranked.scope_id = Some("other".into());
    assert!(ranking
        .list_ranked_pool_members(&ranked)
        .await
        .unwrap()
        .is_empty());
    pool.close().await;
}
