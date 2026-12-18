-- Cohort anchored on request creation. A cross-midnight retry stays with
-- the original request, even when the attempt used a different provider.
-- Count requests only on the first row. The common single-provider case
-- needs a single row. Split only when the final charge belongs elsewhere.
WITH requests AS (
 SELECT u.request_id,(u.created_at AT TIME ZONE $3)::date AS day, u.status AS outcome, u.provider_id AS final_provider,
   u.first_byte_time_ms,
   CASE WHEN coalesce(s.billing_status,u.billing_status)='settled'
          AND coalesce(s.billing_actual_total_cost_usd,u.actual_total_cost_usd) >= 0
          AND coalesce(s.billing_actual_total_cost_usd,u.actual_total_cost_usd) < 'Infinity'::numeric
          AND coalesce(u.request_metadata::jsonb->'usage_pricing_available','true'::jsonb) <> 'false'::jsonb
        THEN round(coalesce(s.billing_actual_total_cost_usd,u.actual_total_cost_usd)::numeric,8) END AS cost
 FROM usage u LEFT JOIN usage_attribution_snapshots a USING(request_id)
 LEFT JOIN usage_settlement_snapshots s USING(request_id)
 WHERE u.created_at >= $1 AND u.created_at < $2
   AND coalesce(a.record_kind,'request') <> 'session'
), attempts AS MATERIALIZED (
 SELECT r.*,c.provider_id AS attempt_provider,c.status,c.status_code,c.latency_ms,
   row_number() OVER trace AS seq,
   count(c.id) OVER trace AS tries,
   bool_or(c.status='success') OVER trace AS any_success,
   (array_agg(c.provider_id) FILTER (WHERE c.status='success') OVER trace)[1] AS recovered_by
 FROM requests r LEFT JOIN request_candidates c ON c.request_id=r.request_id
   AND (c.status IN ('streaming','success','failed','cancelled') OR (c.status='pending' AND c.started_at IS NOT NULL))
 WINDOW trace AS (PARTITION BY r.request_id
   ORDER BY coalesce(c.started_at,c.created_at),c.candidate_index,c.retry_index,c.id
   ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING)
), routes AS (
 -- Match each recovered request once, even if it had several retries.
 SELECT pairs.*,src.name AS from_name,dst.name AS to_name
 FROM (
   SELECT attempt_provider AS from_id,recovered_by AS to_id,count(*) AS requests
   FROM attempts WHERE day=$4::date+1 AND seq=1 AND status='failed'
     AND any_success AND outcome='completed'
   GROUP BY 1,2 ORDER BY 3 DESC,1 NULLS FIRST,2 NULLS FIRST LIMIT 100
 ) pairs
 LEFT JOIN providers src ON src.id=pairs.from_id LEFT JOIN providers dst ON dst.id=pairs.to_id
), events AS (
 SELECT a.day,p.provider_id,a.status,a.status_code,a.tries,a.outcome,a.any_success,
   NOT p.extra AS attempt, NOT p.extra AND a.seq=1 AS first_row,
   CASE WHEN NOT p.extra THEN a.latency_ms END AS latency_ms,
   CASE WHEN a.seq=1 AND p.provider_id IS NOT DISTINCT FROM a.final_provider THEN a.cost END AS cost,
   CASE WHEN a.seq=1 AND p.provider_id IS NOT DISTINCT FROM a.final_provider THEN a.first_byte_time_ms END AS first_byte_time_ms,
   a.seq=1 AND p.provider_id IS NOT DISTINCT FROM a.final_provider AS final_row
 FROM attempts a
 CROSS JOIN LATERAL (VALUES (false,a.attempt_provider),(true,a.final_provider)) p(extra,provider_id)
 WHERE NOT p.extra OR (a.seq=1 AND a.attempt_provider IS DISTINCT FROM a.final_provider)
), grouped AS (
 SELECT day,provider_id,grouping(provider_id)=1 AS rollup,
   count(*) FILTER (WHERE attempt AND tries>0) AS attempts,
   count(*) FILTER (WHERE attempt AND status='success') AS attempt_success,
   count(*) FILTER (WHERE attempt AND status='failed') AS attempts_failed,
   count(*) FILTER (WHERE attempt AND status_code=429) AS rate_limited,
   count(*) FILTER (WHERE attempt AND status_code BETWEEN 500 AND 599) AS upstream_errors,
   count(*) FILTER (WHERE first_row AND tries>0) AS first_attempts,
   count(*) FILTER (WHERE first_row AND status='success') AS first_success,
   count(*) FILTER (WHERE first_row AND tries>1) AS retried,
   count(*) FILTER (WHERE first_row AND status='failed' AND any_success AND outcome='completed') AS recovered,
   count(*) FILTER (WHERE first_row AND outcome='completed') AS final_success,
   count(*) FILTER (WHERE first_row AND outcome='failed') AS final_failed,
   count(*) FILTER (WHERE first_row AND outcome='cancelled') AS cancelled,
   count(*) FILTER (WHERE first_row AND tries=0) AS missing_trace,
   count(*) FILTER (WHERE final_row) AS final_requests,
   count(cost) AS cost_samples, sum(cost)::text AS upstream_cost,
   count(latency_ms) AS latency_samples,
   percentile_cont(0.95) WITHIN GROUP (ORDER BY latency_ms) AS latency_p95_ms,
   count(first_byte_time_ms) AS first_byte_samples,
   percentile_cont(0.95) WITHIN GROUP (ORDER BY first_byte_time_ms) AS first_byte_p95_ms
 FROM events
 GROUP BY GROUPING SETS ((day,provider_id),(day))
)
SELECT to_jsonb(g) || jsonb_build_object('label',p.name) AS value,g.rollup,
  CASE WHEN g.rollup AND g.day=$4::date+1 THEN (SELECT jsonb_agg(to_jsonb(routes)) FROM routes) END AS recoveries
FROM grouped g LEFT JOIN providers p ON p.id=g.provider_id
WHERE g.rollup OR g.day >= $4
ORDER BY day DESC, attempts DESC,provider_id
LIMIT 10001
