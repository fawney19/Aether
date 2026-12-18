WITH lost AS (
 SELECT bucket_start FROM stats_bucket_state
 WHERE projection_version IN ('overview-v1','overview-v2') AND granularity='hour' AND coverage_status='unrecoverable'
   AND bucket_start >= $1::timestamptz - interval '1 hour' AND bucket_start < $2
 UNION
 SELECT bucket_start FROM stats_overview_dirty_events
 WHERE projection_version='overview-v2' AND granularity='hour' AND unrecoverable
   AND bucket_start >= $1::timestamptz - interval '1 hour' AND bucket_start < $2
)
SELECT DISTINCT (instant AT TIME ZONE $3)::date
FROM lost CROSS JOIN LATERAL (VALUES (bucket_start), (bucket_start + interval '1 hour' - interval '1 microsecond')) AS edges(instant)
WHERE instant >= $1 AND instant < $2
