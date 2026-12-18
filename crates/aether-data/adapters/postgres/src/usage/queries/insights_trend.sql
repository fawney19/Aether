-- The comparison query already covers the last two days. For older days
-- only closed, aligned, current buckets can replace the source observations.
WITH hours AS MATERIALIZED (
 SELECT h AS ts, (h AT TIME ZONE $3)::date AS day, t.metrics,
   ($5 AND h >= $1
     AND h+interval '1 hour' <= $2
     AND (h AT TIME ZONE $3)::date=((h+interval '1 hour'-interval '1 microsecond') AT TIME ZONE $3)::date
     AND s.bucket_start IS NOT NULL AND s.source_revision=s.built_revision AND s.coverage_status='complete'
     AND ($4::text IS NOT NULL OR coalesce(t.metrics->>'daily_version'='1',false))
     AND NOT EXISTS (SELECT 1 FROM stats_overview_dirty_events e WHERE e.projection_version='overview-v2'
       AND e.granularity='hour' AND e.bucket_start=h)
     AND ($4::text IS NULL OR NOT EXISTS (
       SELECT 1 FROM stats_overview_hourly p WHERE p.projection_version='overview-v2'
       AND p.bucket_start=h AND p.dimensions->>'credential_owner_id'=$4
       AND (p.metrics->>'daily_version') IS DISTINCT FROM '1'))) AS valid
 -- Generate UTC buckets even when local midnight is on a half or quarter hour.
 FROM generate_series(date_trunc('hour',$1::timestamptz,'UTC'),
      $2::timestamptz-interval '1 microsecond',interval '1 hour') h
 LEFT JOIN stats_bucket_state s ON s.projection_version='overview-v2' AND s.granularity='hour' AND s.bucket_start=h
 LEFT JOIN analytics_hourly_totals t ON $4::text IS NULL AND t.bucket_start=h
   AND t.source_revision=s.built_revision AND t.published_at=s.built_at
), missing AS (
 -- Coalesce adjacent uncovered hours so a cold installation uses one bounded range.
 SELECT ts,ts-row_number() OVER (ORDER BY ts)*interval '1 hour' AS run
 FROM hours WHERE NOT valid
), ranges AS (
 SELECT greatest(min(ts),$1) AS start_at, least(max(ts)+interval '1 hour',$2) AS end_at
 FROM missing GROUP BY run
), pieces AS (
 SELECT h.day, {projected}
 FROM hours h CROSS JOIN LATERAL (
   SELECT h.metrics WHERE $4::text IS NULL
   UNION ALL
   SELECT ph.metrics FROM stats_overview_hourly ph WHERE $4::text IS NOT NULL
     AND ph.projection_version='overview-v2' AND ph.bucket_start=h.ts AND ph.dimensions->>'credential_owner_id'=$4
 ) p
 WHERE h.valid
 GROUP BY h.day
 UNION ALL
 SELECT (created_at AT TIME ZONE $3)::date AS day, {totals}
 FROM {facts}
 WHERE EXISTS (SELECT 1 FROM ranges)
 GROUP BY 1
)
SELECT day, to_jsonb(summary)-'day' AS metrics FROM (
 SELECT day,{sums} FROM pieces g GROUP BY day
) summary ORDER BY day
