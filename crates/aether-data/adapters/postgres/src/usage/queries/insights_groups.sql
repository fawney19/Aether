-- Exact percentiles only for the selected day. Aggregate both days in a
-- single pass, including groups that disappeared or first appeared today.
WITH base AS (
 SELECT f.*, f.created_at >= $2 AS current_day, {dimension} AS dim
 FROM {facts}
 {assignment_join}
 WHERE f.created_at >= $1 AND f.created_at < $3 AND f.record_kind <> 'session'
   AND ($4::text IS NULL OR f.credential_owner_id=$4)
), grouped AS MATERIALIZED (
 SELECT dim,current_day,grouping(dim)=1 AS rollup,
   percentile_cont(0.95) WITHIN GROUP (ORDER BY response_time_ms) FILTER (WHERE current_day) AS latency_p95,
   percentile_cont(0.95) WITHIN GROUP (ORDER BY first_byte_time_ms) FILTER (WHERE current_day) AS first_byte_p95,
   {totals}
 FROM base GROUP BY GROUPING SETS ((dim,current_day),(current_day))
), ranked AS (
 SELECT dim,row_number() OVER (ORDER BY abs(coalesce(sum(CASE WHEN current_day THEN billable::numeric ELSE -billable::numeric END),0)) DESC,
       sum(requests) DESC,dim) AS rank
 FROM grouped WHERE NOT rollup GROUP BY dim
), combined AS (
 SELECT g.current_day, g.rollup, coalesce(r.rank>100,false) AS other,
   CASE WHEN r.rank<=100 THEN g.dim END AS id, max(latency_p95) AS latency_p95,
   max(first_byte_p95) AS first_byte_p95, {sums}
 FROM grouped g
 LEFT JOIN ranked r ON coalesce(g.dim, '')=coalesce(r.dim, '')
   AND (g.dim IS NULL)=(r.dim IS NULL) AND NOT g.rollup
 GROUP BY 1,2,3,4
), page AS (
 SELECT id,other,rollup,max(latency_p95) AS latency_p95,max(first_byte_p95) AS first_byte_p95,
   coalesce((jsonb_agg(to_jsonb(t)) FILTER (WHERE current_day))->0,'{}'::jsonb) AS current,
   coalesce((jsonb_agg(to_jsonb(t)) FILTER (WHERE NOT current_day))->0,'{}'::jsonb) AS previous
 FROM combined t GROUP BY 1,2,3
)
SELECT to_jsonb(page) || jsonb_build_object('label',{label},'project',{project},'department',{department}) AS value,
  page.rollup, page.latency_p95, page.first_byte_p95
FROM page {label_join}
