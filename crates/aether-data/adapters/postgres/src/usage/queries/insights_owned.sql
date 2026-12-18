-- Drive personal reads from the owner index before touching billing metadata.
-- Attribution snapshots win, including an explicit NULL after anonymization.
-- A legacy request without a snapshot must still pass the canonical owner check.
(
 -- Let the planner start with the time index for a very active owner
 -- or the owner index for a sparse one, before fetching pricing facts.
 SELECT a.request_id
 FROM usage_attribution_snapshots a JOIN usage u ON u.request_id=a.request_id
 WHERE a.credential_owner_id=$4 AND u.created_at>={from} AND u.created_at<{until}
 UNION ALL
 SELECT u.request_id FROM usage u
 WHERE u.user_id=$4 AND u.created_at>={from} AND u.created_at<{until}
   AND NOT EXISTS (SELECT 1 FROM usage_attribution_snapshots a WHERE a.request_id=u.request_id)
) own
CROSS JOIN LATERAL (
 SELECT fact.* FROM usage_analytics_facts_v1 fact
 WHERE fact.request_id=own.request_id AND fact.created_at>={from} AND fact.created_at<{until}
   AND fact.credential_owner_id=$4 AND fact.record_kind <> 'session'
 OFFSET 0
) f
