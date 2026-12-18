-- Read-only check before enabling the shared quota reader.
-- Inspect both current products and the immutable grants already purchased.
-- The application's chrono-tz database is authoritative for timezone aliases.
WITH sources AS (
    SELECT 'billing_plan' AS source, id, entitlements_json AS items
    FROM billing_plans
    UNION ALL
    SELECT 'entitlement', id, entitlements_snapshot
    FROM user_plan_entitlements
    WHERE status = 'active' AND expires_at > NOW()
), daily AS (
    SELECT source, id,
           CASE WHEN jsonb_typeof(item -> 'daily_quota_usd') = 'number'
                THEN round((item ->> 'daily_quota_usd')::numeric, 8) END AS amount,
           CASE WHEN item ? 'reset_timezone' THEN btrim(item ->> 'reset_timezone')
                ELSE 'Asia/Shanghai' END AS zone
    FROM sources
    CROSS JOIN LATERAL jsonb_array_elements(
        CASE WHEN jsonb_typeof(items) = 'array' THEN items ELSE '[]'::jsonb END
    ) AS entries(item)
    WHERE item ->> 'type' = 'daily_quota'
), problems AS (
    SELECT source, id, ARRAY['expected_entitlements_array']::text[] AS issues
    FROM sources
    WHERE jsonb_typeof(items) IS DISTINCT FROM 'array'
    UNION ALL
    SELECT source, id, array_remove(ARRAY[
        CASE WHEN bool_or(amount IS NULL OR amount <= 0) THEN 'invalid_amount' END,
        CASE WHEN sum(amount) >= 1000000000000 THEN 'amount_overflow' END,
        CASE WHEN count(DISTINCT zone) > 1 THEN 'mixed_reset_timezones' END,
        CASE WHEN bool_or(tz.name IS NULL) THEN 'check_reset_timezone' END
    ], NULL)
    FROM daily
    LEFT JOIN pg_timezone_names AS tz ON tz.name = daily.zone
    GROUP BY source, id
)
SELECT source, id, issues
FROM problems
WHERE cardinality(issues) > 0
ORDER BY source, id;
